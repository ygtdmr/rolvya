use super::*;
use crate::controller_keys::worker_auth::https::tls::ServerIdentity;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use std::{future::Future, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, watch},
    task::JoinSet,
};

pub struct HumanBrowserServer {
    pub(super) auth: Arc<HumanAuth>,
    pub(super) authority: Arc<RequestAuthority>,
    identity: ServerIdentity,
    pub(super) proxy: Option<super::proxy::TrustedProxy>,
    pub(super) expected: String,
    pub(super) assets: BrowserAssets,
    pub(super) support_url: Option<String>,
    pub(super) streams: Arc<Semaphore>,
    pub(super) active_producers: Arc<std::sync::atomic::AtomicUsize>,
    pub(super) open_bodies: Arc<std::sync::atomic::AtomicUsize>,
    pub(super) producers: Mutex<JoinSet<()>>,
    /// Provider registry for Owner verification requests; `None` keeps the
    /// verification route unavailable.
    pub(super) provider: Option<Arc<crate::controller_keys::provider_accounts::ProviderRegistry>>,
    pub(super) model: Option<crate::controller_keys::provider_accounts::ModelAccess>,
    /// Receives signed GitHub deliveries; `None` means that the route does not exist.
    pub(super) github: Option<Arc<crate::controller_keys::github_app::GitHubRemote>>,
}
impl HumanBrowserServer {
    /// Trusted local controller-host startup. Requires an existing installation,
    /// enrolled identities/memberships and a public-PKI validated TLS identity.
    /// It does not enable enrollment, mail, ownership binding or paid execution.
    pub async fn open(
        bootstrap: &ControllerBootstrap,
        identity: ServerIdentity,
        canonical_origin: &str,
        assets: BrowserAssets,
    ) -> Result<Arc<Self>, AuthError> {
        let auth = HumanAuth::open(bootstrap).await?;
        Self::build(auth, identity, canonical_origin, assets)
    }
    pub(in crate::controller_keys) async fn open_operational(
        bootstrap: &ControllerBootstrap,
        identity: ServerIdentity,
        canonical_origin: &str,
        assets: BrowserAssets,
        email: Option<super::super::super::operational_mail::SmtpConfiguration>,
        support: Option<String>,
    ) -> Result<Arc<Self>, AuthError> {
        let mut auth = HumanAuth::open(bootstrap).await?;
        if let Some(config) = email {
            let mail = Arc::new(
                super::super::super::operational_mail::OperationalEmail::inspect(
                    bootstrap,
                    config,
                    canonical_origin,
                )
                .await
                .map_err(|_| AuthError::Unavailable)?,
            );
            auth.mail = mail.clone();
            auth.delivery = mail;
        }
        let mut server = Self::build(auth, identity, canonical_origin, assets)?;
        Arc::get_mut(&mut server)
            .ok_or(AuthError::Unavailable)?
            .support_url = support;
        Ok(server)
    }
    /// Installs the planning authority before the server is shared. Production
    /// never calls this and keeps [`ClosedPlanning`](crate::orchestration::planning::ClosedPlanning).
    pub(in crate::controller_keys) fn install_planning(
        server: &mut Arc<Self>,
        planning: Arc<dyn crate::orchestration::planning::PlanningAuthority>,
    ) -> Result<(), AuthError> {
        let server = Arc::get_mut(server).ok_or(AuthError::Unavailable)?;
        Arc::get_mut(&mut server.auth)
            .ok_or(AuthError::Unavailable)?
            .planning = planning;
        Ok(())
    }
    /// ADR 0052: accepts connections from these proxy addresses only, and takes the
    /// visitor's address from them. Without this call no forwarded header is accepted.
    pub(in crate::controller_keys) fn install_proxy(
        server: &mut Arc<Self>,
        addresses: Vec<std::net::IpAddr>,
    ) -> Result<(), AuthError> {
        let server = Arc::get_mut(server).ok_or(AuthError::Unavailable)?;
        let proxy = super::proxy::TrustedProxy::new(addresses, &server.expected)?;
        server.proxy = Some(proxy);
        Ok(())
    }
    /// PROD-04: accepts signed deliveries for the App that the host configuration names.
    pub(in crate::controller_keys) fn install_github(
        server: &mut Arc<Self>,
        github: Arc<crate::controller_keys::github_app::GitHubRemote>,
    ) -> Result<(), AuthError> {
        Arc::get_mut(server).ok_or(AuthError::Unavailable)?.github = Some(github);
        Ok(())
    }
    /// ADR 0059: the model account that the host configuration names, with its check.
    pub(in crate::controller_keys) fn install_model(
        server: &mut Arc<Self>,
        access: crate::controller_keys::provider_accounts::ModelAccess,
        registry: Arc<crate::controller_keys::provider_accounts::ProviderRegistry>,
    ) -> Result<(), AuthError> {
        let server = Arc::get_mut(server).ok_or(AuthError::Unavailable)?;
        server.model = Some(access);
        server.provider = Some(registry);
        Ok(())
    }
    /// Read and verification side of the configured activity archive.
    pub(in crate::controller_keys) fn install_activity(
        server: &mut Arc<Self>,
        archive: Arc<crate::controller_keys::activity::ActivityArchive>,
    ) -> Result<(), AuthError> {
        let server = Arc::get_mut(server).ok_or(AuthError::Unavailable)?;
        Arc::get_mut(&mut server.auth)
            .ok_or(AuthError::Unavailable)?
            .activity = Some(archive);
        Ok(())
    }
    /// RC-09: the offline run's loopback mail. Production never does, so email
    /// sign-in stays unavailable there.
    #[cfg(feature = "offline-validation")]
    pub(in crate::controller_keys) fn install_mail(
        server: &mut Arc<Self>,
        mail: Arc<super::super::super::operational_mail::OperationalEmail>,
    ) -> Result<(), AuthError> {
        let server = Arc::get_mut(server).ok_or(AuthError::Unavailable)?;
        let auth = Arc::get_mut(&mut server.auth).ok_or(AuthError::Unavailable)?;
        auth.mail = mail.clone();
        auth.delivery = mail;
        Ok(())
    }
    /// Installs the provider registry used by Owner verification requests.
    /// Production never does, so the route stays unavailable there.
    #[cfg(feature = "offline-validation")]
    pub(in crate::controller_keys) fn install_provider_registry(
        server: &mut Arc<Self>,
        registry: Arc<crate::controller_keys::provider_accounts::ProviderRegistry>,
    ) -> Result<(), AuthError> {
        Arc::get_mut(server).ok_or(AuthError::Unavailable)?.provider = Some(registry);
        Ok(())
    }
    fn build(
        mut auth: HumanAuth,
        identity: ServerIdentity,
        canonical_origin: &str,
        assets: BrowserAssets,
    ) -> Result<Arc<Self>, AuthError> {
        origin(canonical_origin)?;
        let authority = Arc::new(RequestAuthority::default());
        auth.transport = authority.clone();
        auth.browser_authority = authority.clone();
        Ok(Arc::new(Self {
            auth: Arc::new(auth),
            authority,
            identity,
            proxy: None,
            expected: canonical_origin.to_owned(),
            assets,
            support_url: None,
            streams: Arc::new(Semaphore::new(16)),
            active_producers: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            open_bodies: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            producers: Mutex::new(JoinSet::new()),
            provider: None,
            model: None,
            github: None,
        }))
    }
    /// Only accepted rustls connections reach the private Axum router. Forwarded
    /// transport/identity headers are rejected unless a trusted proxy is configured.
    pub async fn serve(
        self: Arc<Self>,
        listener: TcpListener,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), AuthError> {
        let connections = Arc::new(Semaphore::new(64));
        let acceptor = tokio_rustls::TlsAcceptor::from(self.identity.config.clone());
        let (stop, stopped) = watch::channel(false);
        let mut tasks = JoinSet::new();
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                _=&mut shutdown=>break,
                Some(_)=tasks.join_next(),if !tasks.is_empty()=>{},
                incoming=listener.accept(),if tasks.len()<64=>{
                    let (socket,peer)=incoming.map_err(|_|AuthError::Unavailable)?;
                    // Before TLS and without a connection slot: strangers cost nothing.
                    if self.proxy.as_ref().is_some_and(|p| !p.trusts(peer.ip())) {continue}
                    let Ok(permit)=connections.clone().try_acquire_owned() else {continue};
                    let state=self.clone();let acceptor=acceptor.clone();let mut stopping=stopped.clone();
                    tasks.spawn(async move {
                        let _permit=permit;
                        let Ok(Ok(tls))=tokio::time::timeout(Duration::from_secs(5),acceptor.accept(socket)).await else {return};
                        let mut exporter=Zeroizing::new([0u8;32]);
                        if tls.get_ref().1.export_keying_material(&mut *exporter,b"EXPORTER-Rolvya-human-browser-v1",Some(b"control-v1")).is_err(){return}
                        let channel=Channel {peer:peer.ip(),exporter:Sha256::digest(exporter.as_slice()).into()};
                        let router=axum::Router::new().fallback(routes::handle).layer(axum::Extension(channel)).with_state(state);
                        let service=TowerToHyperService::new(router);
                        let mut builder=hyper::server::conn::http1::Builder::new();
                        builder.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(5)).max_headers(40).max_buf_size(16384).half_close(false);
                        let connection=builder.serve_connection(TokioIo::new(tls),service);tokio::pin!(connection);
                        tokio::select! {
                            _=&mut connection=>{},
                            _=tokio::time::sleep(Duration::from_secs(120))=>{},
                            _=stopping.changed()=>{connection.as_mut().graceful_shutdown();let _=tokio::time::timeout(Duration::from_secs(2),&mut connection).await;}
                        }
                    });
                }
            }
        }
        let _ = stop.send(true);
        if tokio::time::timeout(Duration::from_secs(5), async {
            while tasks.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        }
        let mut producers =
            std::mem::take(&mut *self.producers.lock().map_err(|_| AuthError::Unavailable)?);
        if tokio::time::timeout(Duration::from_secs(10), async {
            while producers.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            producers.abort_all();
            while producers.join_next().await.is_some() {}
        }
        Ok(())
    }
    #[cfg(test)]
    pub(in crate::controller_keys::human_auth::sessions) fn fixture(
        auth: HumanAuth,
        identity: ServerIdentity,
        canonical_origin: &str,
        assets: BrowserAssets,
    ) -> Arc<Self> {
        Self::build(auth, identity, canonical_origin, assets).unwrap()
    }
}
