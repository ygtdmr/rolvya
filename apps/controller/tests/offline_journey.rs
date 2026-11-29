//! RC-04 PR 4: the installed offline binary, driven only through its host commands
//! and HTTPS, from empty disk to published simulated pull requests. The same test
//! runs in a container without network (`scripts/offline-container-journey.sh`).
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Method;
use ring::signature::KeyPair;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const PASSWORD: &str = "offline-unique-human-password";
const EMAIL: &str = "owner@example.test";
const PROJECT: &str = "project-o";
const BASE: &str = "/api/control/v1/projects/project-o";
const PROVIDER_KEY: &str = "offline-installed-provider-key";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn private(path: &Path, bytes: &[u8]) {
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    f.write_all(bytes).unwrap();
    f.sync_all().unwrap();
}
fn command() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rolvya-controller-offline"));
    c.env_clear().env("PATH", "/usr/bin:/bin");
    c
}
/// One host command. Output is JSON or plain text.
fn host(args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = command()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(input);
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}
fn host_json(args: &[&str], input: &Value) -> Value {
    let out = host(args, &serde_json::to_vec(input).unwrap())
        .unwrap_or_else(|e| panic!("{}: {e}", args[0]));
    serde_json::from_slice(&out).unwrap()
}
/// A throwaway RSA key for the simulated GitHub App, as base64 PKCS#8 DER. A
/// container without OpenSSL receives the PEM file from outside.
fn app_key(root: &Path) -> String {
    let path = match std::env::var("ROLVYA_OFFLINE_APP_KEY") {
        Ok(path) => PathBuf::from(path),
        Err(_) => {
            let path = root.join("app.pem");
            let status = Command::new("openssl")
                .args([
                    "genpkey",
                    "-algorithm",
                    "RSA",
                    "-pkeyopt",
                    "rsa_keygen_bits:2048",
                ])
                .arg("-out")
                .arg(&path)
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
            path
        }
    };
    let pem = fs::read_to_string(path).unwrap();
    pem.lines().filter(|l| !l.starts_with("-----")).collect()
}

struct Browser {
    client: reqwest::Client,
    base: String,
    cookies: BTreeMap<String, String>,
    csrf: String,
}
impl Browser {
    async fn send(&mut self, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.base))
            .header("sec-fetch-site", "same-origin")
            .header("origin", &self.base)
            .header("x-rolvya-csrf", &self.csrf);
        if !self.cookies.is_empty() {
            let cookies: Vec<_> = self
                .cookies
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            request = request.header("cookie", cookies.join("; "));
        }
        if let Some(v) = body {
            request = request
                .header("content-type", "application/json")
                .body(serde_json::to_vec(&v).unwrap());
        }
        let response = request.send().await.unwrap();
        for v in response.headers().get_all("set-cookie") {
            let pair = v.to_str().unwrap().split(';').next().unwrap();
            let (k, v) = pair.split_once('=').unwrap();
            self.cookies.insert(k.to_owned(), v.to_owned());
        }
        let status = response.status().as_u16();
        let body = response.bytes().await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }
    async fn get(&mut self, path: &str) -> Value {
        let (status, v) = self.send(Method::GET, path, None).await;
        assert_eq!(status, 200, "{path} {v}");
        v
    }
    async fn post(&mut self, path: &str, body: Value) -> Value {
        let (status, v) = self.send(Method::POST, path, Some(body)).await;
        assert_eq!(status, 200, "{path} {v}");
        v
    }
    /// The panel's exact-action ceremony with a fresh password proof.
    async fn ceremony(&mut self, path: &str, proposal: Value) {
        let prepared = self
            .post(path, json!({"stage":"prepare","proposal":proposal}))
            .await;
        let action = prepared["action"].clone();
        self.post(path, json!({"stage":"password","proposal":proposal,"action":action,"password":PASSWORD,"totp":null}))
            .await;
        self.post(
            path,
            json!({"stage":"execute","proposal":proposal,"action":action}),
        )
        .await;
    }
    async fn consent(&mut self, path: &str, prepare: Value) {
        let path = format!("{BASE}/connections/{path}");
        let prepared = self.post(&format!("{path}/prepare"), prepare).await;
        self.ceremony(
            &path,
            json!({"proposal":prepared["proposal"],"digest":prepared["digest"],"confirm":true}),
        )
        .await;
    }
}

/// The installed service; killed if the test fails.
struct Service(Child);
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Installation {
    root: tempfile::TempDir,
    config: PathBuf,
    origin: String,
    listen: std::net::SocketAddr,
    root_certificate: rustls::pki_types::CertificateDer<'static>,
    issuer: ring::signature::Ed25519KeyPair,
}
impl Installation {
    /// Directories and configuration only; every state change is a host command.
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let path = |s: &str| root.path().join(s);
        for name in [
            "data",
            "keys",
            "scratch",
            "web",
            "backups",
            "backup-keys",
            "config",
        ] {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(path(name))
                .unwrap();
        }
        let pkcs8 =
            ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
                .unwrap();
        let issuer = ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        private(&path("config/enrollment.pub"), issuer.public_key().as_ref());
        let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        private(&path("config/leaf.der"), certificate.cert.der());
        private(
            &path("config/tls.der"),
            &certificate.signing_key.serialize_der(),
        );
        let app = b"void 0;";
        let sri = STANDARD.encode(sha2::Sha384::digest(app));
        let html = format!(
            "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src &#39;none&#39;; script-src &#39;self&#39;; style-src-attr &#39;none&#39;; connect-src &#39;self&#39;; object-src &#39;none&#39;\"><script src=\"/app.fixture.js\" integrity=\"sha384-{sri}\"></script>"
        );
        for (name, bytes) in [
            ("index.html", html.as_bytes()),
            ("app.fixture.js", app.as_slice()),
            ("sw.js", b"void 0;"),
            ("manifest.webmanifest", b"{}"),
        ] {
            private(&path("web").join(name), bytes);
        }
        let web = path("web");
        let digest = host(&["asset-digest", web.to_str().unwrap()], b"").unwrap();
        let key = path("backup-keys/backup.key");
        host(&["generate-secret", key.to_str().unwrap()], b"").unwrap();
        // A free loopback port; the listener is bound by the service itself.
        let listen = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let origin = format!("https://localhost:{}", listen.port());
        let value = json!({
            "version":1,
            "service_uid":rustix::process::geteuid().as_raw(),
            "database":path("data/controller.sqlite"),
            "custody":path("keys"),
            "scratch":path("scratch"),
            "assets":web,
            "asset_sha256":String::from_utf8(digest).unwrap().trim(),
            "backup_destination":path("backups"),
            "backup_key":key,
            "identity_verifier_key":path("config/enrollment.pub"),
            "identity_verifier_sha256":hex(&Sha256::digest(issuer.public_key().as_ref())),
            "canonical_origin":origin,
            "listen":listen,
            "certificate_chain":[path("config/leaf.der")],
            "tls_key":path("config/tls.der"),
            "support_url":null,
            "email":null,
            "offline_validation":true,
        });
        let config = path("config/deployment.json");
        private(&config, &serde_json::to_vec(&value).unwrap());
        Self {
            config,
            origin,
            listen,
            root_certificate: certificate.cert.der().clone(),
            issuer,
            root,
        }
    }
    fn config(&self) -> &str {
        self.config.to_str().unwrap()
    }
    /// Setup, project and the signed synthetic first human; returns its identifier.
    fn enroll(&self) -> String {
        let c = self.config();
        let setup: Value =
            serde_json::from_slice(&host(&["prepare-setup", c], b"").unwrap()).unwrap();
        host(
            &["initialize", c],
            &serde_json::to_vec(&json!({"request":setup["id"],"sha256":setup["sha256"]})).unwrap(),
        )
        .unwrap();
        // Project and simulated ceiling precede the first human.
        let project = serde_json::to_vec(&json!({"project":PROJECT,"ceiling_minor":100})).unwrap();
        host(&["offline-project-intake", c], &project).unwrap();
        assert!(host(&["offline-project-intake", c], &project).is_err());
        let request = host_json(
            &["prepare-human", c],
            &json!({"spec":{"email":EMAIL,"methods":["password"],"email_login":false},"password":PASSWORD}),
        );
        #[derive(serde::Serialize)]
        struct Statement {
            version: u32,
            request_id: String,
            installation: String,
            recipient: String,
            request_sha256: String,
            identity_evidence_sha256: String,
            verified_at: i64,
            expires_at: i64,
        }
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let statement = Statement {
            version: 1,
            request_id: text(&request["id"]),
            installation: text(&request["payload"]["installation"]),
            recipient: EMAIL.into(),
            request_sha256: text(&request["sha256"]),
            identity_evidence_sha256: hex(&Sha256::digest(
                b"synthetic independent issuer; not a real human identity",
            )),
            verified_at: now,
            expires_at: now + 120,
        };
        let mut message = b"rolvya/independent-first-human/v1\0".to_vec();
        message.extend(serde_json::to_vec(&statement).unwrap());
        let signature = STANDARD.encode(self.issuer.sign(&message).as_ref());
        let proof = self.root.path().join("config/proof.json");
        private(
            &proof,
            &serde_json::to_vec(&json!({"statement":statement,"signature":signature})).unwrap(),
        );
        let out = host(
            &["enroll-human", c, proof.to_str().unwrap()],
            PASSWORD.as_bytes(),
        )
        .unwrap();
        String::from_utf8(out)
            .unwrap()
            .trim()
            .strip_prefix("enrolled human ")
            .unwrap()
            .to_owned()
    }
    fn serve(&self) -> Service {
        Service(
            command()
                .env("TMPDIR", std::env::temp_dir())
                .args(["serve", self.config()])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        )
    }
    async fn login(&self) -> Browser {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(self.root_certificate.clone()).unwrap();
        let tls = rustls::ClientConfig::builder_with_provider(
            rustls::crypto::ring::default_provider().into(),
        )
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
        let mut b = Browser {
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(10))
                .tls_backend_preconfigured(tls)
                .build()
                .unwrap(),
            base: self.origin.clone(),
            cookies: BTreeMap::new(),
            csrf: String::new(),
        };
        for _ in 0..200 {
            if tokio::net::TcpStream::connect(self.listen).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let context = b.get("/api/control/v1/auth/context").await;
        b.csrf = context["csrf"].as_str().unwrap().to_owned();
        b.post(
            "/api/control/v1/auth/password",
            json!({"email":EMAIL,"password":PASSWORD}),
        )
        .await;
        let session = b.get("/api/control/v1/auth/session").await;
        b.csrf = session["csrf"].as_str().unwrap().to_owned();
        b
    }
    async fn database(&self) -> sqlx::SqlitePool {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(self.root.path().join("data/controller.sqlite"))
            .read_only(true);
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap()
    }
}
async fn wait(db: &sqlx::SqlitePool, sql: &'static str, expected: i64) {
    let mut n = -1;
    for _ in 0..900 {
        n = sqlx::query_scalar(sql).fetch_one(db).await.unwrap_or(-1);
        if n == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{sql}: {n}, expected {expected}");
}
/// Every route stays on loopback, so nothing in this run could reach another host.
fn assert_no_network() {
    let routes = fs::read_to_string("/proc/net/route").unwrap();
    assert_eq!(routes.lines().skip(1).count(), 0, "{routes}");
    // Absent when IPv6 is disabled; the interface is the last column.
    let routes = fs::read_to_string("/proc/net/ipv6_route").unwrap_or_default();
    assert!(
        routes
            .lines()
            .all(|l| l.split_whitespace().last() == Some("lo")),
        "{routes}"
    );
    let external = "192.0.2.1:443".parse().unwrap();
    assert_eq!(
        std::net::TcpStream::connect_timeout(&external, Duration::from_secs(2))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::NetworkUnreachable
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn installed_offline_binary_runs_from_empty_disk_to_simulated_pull_requests() {
    if std::env::var_os("ROLVYA_REQUIRE_NO_NETWORK").is_some() {
        assert_no_network();
    }
    let i = Installation::new();
    let human = i.enroll();
    let c = i.config();
    let intake = |name: &str, body: Value| host_json(&[name, c], &body);
    // Simulated credentials, all on the host.
    let binding = intake(
        "prepare-binding",
        json!({"project":PROJECT,"human":human,"legacy":"offline-project-owner"}),
    );
    let draft = intake(
        "offline-provider-intake",
        json!({"project":PROJECT,"request":"intake-provider","secret":PROVIDER_KEY}),
    );
    let accounts = intake(
        "offline-aws-intake",
        json!({"project":PROJECT,"request":"intake-aws"}),
    );
    let repository = intake(
        "offline-git-intake",
        json!({"project":PROJECT,"request":"intake-git","pkcs8":app_key(i.root.path())}),
    );
    let mut service = i.serve();
    let mut owner = i.login().await;
    owner
        .post(
            "/api/control/v1/auth/project-binding",
            json!({"approval":binding["id"],"confirm":true}),
        )
        .await;
    // Owner consents in the browser; every one is an exact action.
    let goal = json!({"goal":"Installed offline goal","confirm":true});
    let (refused, _) = owner
        .send(
            Method::POST,
            &format!("{BASE}/plan/draft"),
            Some(goal.clone()),
        )
        .await;
    assert_eq!(refused, 503, "no verified model provider, no plan");
    owner
        .consent(
            "provider",
            json!({"change":{"operation":"enroll","draft":draft},"confirm":true}),
        )
        .await;
    owner
        .post(
            &format!("{BASE}/connections/provider/verify"),
            json!({"connection":"offline-connection","expectedVersion":1,"evidence":"offline-evidence-1"}),
        )
        .await;
    owner
        .consent(
            "github/repository",
            json!({"binding":repository,"confirm":true}),
        )
        .await;
    let plan = owner.post(&format!("{BASE}/plan/draft"), goal).await;
    owner
        .ceremony(
            &format!("{BASE}/plan/activation"),
            json!({"planId":"main","version":1,"fingerprint":plan["fingerprint"],"confirm":true}),
        )
        .await;
    for account in accounts.as_array().unwrap() {
        owner
            .consent("aws/account", json!({"enrollment":account,"confirm":true}))
            .await;
    }
    // Worker, independent verifier process, acceptance and publication.
    let db = i.database().await;
    wait(&db, "SELECT count(*) FROM task_acceptances", 4).await;
    wait(
        &db,
        "SELECT count(*) FROM git_publication_events WHERE kind='pr_created'",
        2,
    )
    .await;
    for (sql, expected) in [
        ("SELECT count(*) FROM coding_verifier_reports", 2),
        ("SELECT count(*) FROM aws_launch_requests", 5),
        (
            "SELECT count(*) FROM secret_events WHERE request_id LIKE 'planner-%'",
            1,
        ),
        // Simulated invoices closed every hold.
        (
            "SELECT count(*) FROM provider_capacity_reservations WHERE state='released'",
            3,
        ),
        (
            "SELECT count(*) FROM financial_events WHERE kind='reconcile'",
            3,
        ),
    ] {
        wait(&db, sql, expected).await;
    }
    db.close().await;
    // Orderly stop, and no plaintext credential anywhere on the data disk.
    rustix::process::kill_process(
        rustix::process::Pid::from_raw(service.0.id() as i32).unwrap(),
        rustix::process::Signal::TERM,
    )
    .unwrap();
    let mut log = String::new();
    service
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut log)
        .unwrap();
    assert!(service.0.wait().unwrap().success(), "{log}");
    assert!(log.contains("\"offline_validation_profile\""), "{log}");
    for entry in fs::read_dir(i.root.path().join("data")).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        for secret in [PROVIDER_KEY, PASSWORD] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
    }
    let readiness: Value = serde_json::from_slice(&host(&["readiness", c], b"").unwrap()).unwrap();
    assert_eq!(readiness["billable_execution_allowed"], false);
}
