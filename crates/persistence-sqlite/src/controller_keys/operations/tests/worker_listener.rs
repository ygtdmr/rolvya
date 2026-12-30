//! ADR 0057: the optional worker listener of an installed controller.
use super::*;
use crate::controller_keys::{
    human_auth::sessions::https::BrowserAssets,
    worker_auth::https::tls::{CertificatePin, ServerIdentity, pinned_client},
};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use std::{sync::Arc, time::Duration};

fn section(port: u16, networks: &[&str]) -> serde_json::Value {
    serde_json::json!({
        "listen": format!("0.0.0.0:{port}"),
        "origin": format!("https://workers.example.org:{port}"),
        "certificate": "/etc/rolvya/tls/worker.der",
        "tls_key": "/etc/rolvya/tls/worker-key.der",
        "allowed_networks": networks,
    })
}
fn parsed(section: serde_json::Value) -> Result<DeploymentConfig, OperationError> {
    let mut c = serde_json::to_value(config()).unwrap();
    c["worker_listener"] = section;
    let c: DeploymentConfig =
        serde_json::from_value(c).map_err(|_| OperationError::InvalidConfiguration)?;
    c.validate().map(|()| c)
}
#[test]
fn the_listener_is_absent_by_default_and_strictly_configured() {
    const NETWORK: &str = "2001:db8:1::/56";
    assert!(config().worker_listener.is_none());
    assert!(parsed(section(8444, &[NETWORK])).is_ok());
    let mut literal = section(8444, &[NETWORK, "10.20.0.0/24"]);
    literal["listen"] = "[2001:db8::1]:8444".into();
    literal["origin"] = "https://[2001:db8::1]:8444".into();
    assert!(parsed(literal).is_ok());
    // Every address, none, too many, the panel's port and a privileged port.
    for (port, networks) in [
        (8444, &["::/0"][..]),
        (8444, &["0.0.0.0/0"]),
        (8444, &[]),
        (
            8444,
            &[
                "10.0.1.0/24",
                "10.0.2.0/24",
                "10.0.3.0/24",
                "10.0.4.0/24",
                "10.0.5.0/24",
            ],
        ),
        (8443, &[NETWORK]),
        (1023, &[NETWORK]),
    ] {
        assert!(
            parsed(section(port, networks)).is_err(),
            "{port} {networks:?}"
        );
    }
    for (field, value) in [
        ("origin", "http://workers.example.org:8444"),
        ("origin", "https://workers.example.org"),
        ("origin", "https://workers.example.org:9000"),
        ("origin", "https://workers.example.org:8444/"),
        ("origin", "https://user@workers.example.org:8444"),
        ("certificate", "worker.der"),
        ("certificate", "/var/lib/rolvya/worker.der"),
        ("tls_key", "/opt/rolvya/web/worker-key.der"),
        ("tls_key", "/var/lib/rolvya-backup-keys/worker-key.der"),
        ("unknown", "value"),
    ] {
        let mut s = section(8444, &[NETWORK]);
        s[field] = value.into();
        assert!(parsed(s).is_err(), "{field} {value}");
    }
}

struct Host {
    fixture: Fixture,
    panel: CertificateDer<'static>,
    panel_key: Vec<u8>,
    worker: CertificateDer<'static>,
    port: u16,
}
impl Host {
    /// An enrolled controller with one listener for workers on loopback.
    async fn new(networks: &[&str]) -> Self {
        let mut f = Fixture::new().await;
        f.initialize().await;
        f.enroll().await;
        f.op.close().await;
        let own = || {
            let mut p = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
            p.not_after = rcgen::date_time_ymd(2030, 1, 1);
            let key = rcgen::KeyPair::generate().unwrap();
            (
                p.self_signed(&key).unwrap().der().clone(),
                key.serialize_der(),
            )
        };
        let ((panel, panel_key), (worker, worker_key)) = (own(), own());
        let tls = f.root.path().join("config");
        let port = free_port();
        f.config.worker_listener = Some(WorkerListenerConfig {
            listen: ([127, 0, 0, 1], port).into(),
            origin: format!("https://localhost:{port}"),
            certificate: tls.join("worker.der"),
            tls_key: tls.join("worker-key.der"),
            allowed_networks: networks
                .iter()
                .map(|n| (*n).to_owned().try_into().unwrap())
                .collect(),
        });
        write_private(&tls.join("worker.der"), &worker);
        write_private(&tls.join("worker-key.der"), &worker_key);
        Self {
            fixture: f,
            panel,
            panel_key,
            worker,
            port,
        }
    }
    async fn service(&self) -> Result<ControllerService, OperationError> {
        let operator = HostOperator::open(self.fixture.config.clone()).await?;
        let assets = BrowserAssets::load(&self.fixture.config.assets)
            .await
            .unwrap();
        let identity = ServerIdentity::fixture(
            vec![self.panel.clone()],
            PrivatePkcs8KeyDer::from(self.panel_key.clone()).into(),
        );
        ControllerService::fixture(operator, identity, assets)
            .await?
            .with_worker_listener()
            .await
    }
    /// What a peer that trusts exactly `pin` gets for a request without a credential.
    async fn ask(&self, pin: CertificatePin, path: &str) -> Option<(u16, serde_json::Value)> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .tls_backend_preconfigured((*pinned_client(pin).unwrap()).clone())
            .build()
            .unwrap();
        let reply = client
            .post(format!("https://localhost:{}{path}", self.port))
            .header("content-type", "application/json")
            .body(r#"{"version":1,"request_id":"stranger","operation":{"assignment":{}}}"#)
            .send()
            .await
            .ok()?;
        let status = reply.status().as_u16();
        let body = reply.bytes().await.unwrap();
        Some((status, serde_json::from_slice(&body).unwrap()))
    }
}
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
struct Running {
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<Result<(), OperationError>>,
}
async fn start(service: ControllerService) -> Running {
    let panel = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = panel.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(service.serve_listener(panel, async {
        let _ = stopped.await;
    }));
    // The worker port is bound before the panel accepts its first connection.
    tokio::net::TcpStream::connect(address).await.unwrap();
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    Running { stop, task }
}
impl Running {
    async fn end(self) {
        self.stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(30), self.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}
#[tokio::test]
async fn an_installed_listener_shows_its_own_certificate_and_admits_nobody() {
    let host = Host::new(&["127.0.0.0/16"]).await;
    let running = start(host.service().await.unwrap()).await;
    let pin = CertificatePin::of(&host.worker);
    let (status, reply) = host.ask(pin, "/v1/worker").await.unwrap();
    assert!((400..500).contains(&status), "{status} {reply}");
    assert!(reply["code"].is_string(), "{reply}");
    // The panel is not reachable through this port.
    assert_eq!(host.ask(pin, "/").await.unwrap().0, 404);
    assert_eq!(host.ask(pin, "/health/live").await.unwrap().0, 404);
    // Another certificate of the same host and name is not accepted.
    assert!(
        host.ask(CertificatePin::of(&host.panel), "/v1/worker")
            .await
            .is_none()
    );
    running.end().await;
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", host.port))
            .await
            .is_err()
    );
}
#[tokio::test]
async fn a_peer_outside_the_worker_networks_gets_no_tls() {
    let host = Host::new(&["10.20.0.0/24", "2001:db8:1::/56"]).await;
    let running = start(host.service().await.unwrap()).await;
    use tokio::io::AsyncReadExt;
    let mut peer = tokio::net::TcpStream::connect(("127.0.0.1", host.port))
        .await
        .unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(2), peer.read(&mut [0; 1]))
        .await
        .expect("closed at once, not after the handshake limit");
    assert!(matches!(closed, Ok(0) | Err(_)));
    assert!(
        host.ask(CertificatePin::of(&host.worker), "/v1/worker")
            .await
            .is_none()
    );
    running.end().await;
}
#[tokio::test]
async fn an_unusable_certificate_or_address_stops_the_start() {
    let mut host = Host::new(&["127.0.0.0/16"]).await;
    let taken = std::net::TcpListener::bind(("127.0.0.1", host.port)).unwrap();
    let service = host.service().await.unwrap();
    let panel = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    assert_eq!(
        service.serve_listener(panel, std::future::pending()).await,
        Err(OperationError::Unavailable)
    );
    drop(taken);
    let origin = |c: &mut DeploymentConfig, host: &str, port: u16| {
        c.worker_listener.as_mut().unwrap().origin = format!("https://{host}:{port}");
    };
    origin(&mut host.fixture.config, "other.example.org", host.port);
    assert_eq!(
        host.service().await.err(),
        Some(OperationError::Unauthorized)
    );
    origin(&mut host.fixture.config, "localhost", host.port);
    // A chain has no place here: workers know one certificate.
    let mut two = host.worker.to_vec();
    two.extend_from_slice(&host.panel);
    let path = host
        .fixture
        .config
        .worker_listener
        .as_ref()
        .unwrap()
        .certificate
        .clone();
    std::fs::remove_file(&path).unwrap();
    write_private(&path, &two);
    assert_eq!(
        host.service().await.err(),
        Some(OperationError::InvalidConfiguration)
    );
}
/// The verifier itself, for cases that a running listener cannot show.
#[test]
fn a_pin_replaces_neither_the_name_nor_the_dates() {
    use rustls::{
        client::danger::ServerCertVerifier,
        pki_types::{ServerName, UnixTime},
    };
    let issue = |name: &str, until: i32| {
        let mut p = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
        p.not_before = rcgen::date_time_ymd(2026, 1, 1);
        p.not_after = rcgen::date_time_ymd(until, 1, 1);
        p.self_signed(&rcgen::KeyPair::generate().unwrap())
            .unwrap()
            .der()
            .clone()
    };
    let now = UnixTime::since_unix_epoch(Duration::from_secs(1_800_000_000)); // January 2027
    let accepts = |pin: &CertificateDer<'_>, shown: &CertificateDer<'_>, name: &'static str| {
        let verifier: Arc<dyn ServerCertVerifier> =
            crate::controller_keys::worker_auth::https::tls::pinned_verifier(CertificatePin::of(
                pin,
            ));
        verifier
            .verify_server_cert(shown, &[], &ServerName::try_from(name).unwrap(), &[], now)
            .is_ok()
    };
    let current = issue("2001:db8::1", 2030);
    assert!(accepts(&current, &current, "2001:db8::1"));
    assert!(!accepts(&current, &current, "2001:db8::2"));
    assert!(!accepts(
        &current,
        &issue("2001:db8::1", 2030),
        "2001:db8::1"
    ));
    let expired = issue("2001:db8::1", 2027);
    assert!(!accepts(&expired, &expired, "2001:db8::1"));
    // The same address as a configured origin writes it.
    let key = rcgen::KeyPair::generate().unwrap();
    let own = rcgen::CertificateParams::new(vec!["2001:db8::1".to_owned()])
        .map(|mut p| {
            p.not_after = rcgen::date_time_ymd(2030, 1, 1);
            p.self_signed(&key).unwrap().der().clone()
        })
        .unwrap();
    let key = PrivatePkcs8KeyDer::from(key.serialize_der());
    assert!(ServerIdentity::from_own_der(vec![own], key.into(), "[2001:db8::1]").is_ok());
}
#[test]
fn a_pin_has_one_spelling() {
    let pin = |v: &str| CertificatePin::try_from(v.to_owned()).is_ok();
    assert!(pin(&"0a".repeat(32)));
    for wrong in [
        "",
        &"0a".repeat(31),
        &"0a".repeat(33),
        &"0A".repeat(32),
        &"+a".repeat(32),
        &"é".repeat(32),
    ] {
        assert!(!pin(wrong), "{wrong}");
    }
}
