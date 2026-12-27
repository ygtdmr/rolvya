//! RC-05 installed acceptance journey: one optimized or test-built offline binary,
//! driven only through its host commands and HTTPS, from empty disk to published
//! simulated pull requests. Used by the release tool (feature `journey`) and, by
//! path, by `apps/controller/tests/offline_journey.rs`. It grants no authority.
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
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Every stage of a complete run, in order. A run that ends early is a failure.
pub const STAGES: [&str; 20] = [
    "installation-from-empty-disk",
    "host-intakes",
    "password-login-and-binding",
    "email-sign-in-after-signed-offline-delivery",
    "planning-denied-before-verified-provider",
    "owner-consents",
    "plan-draft-and-exact-activation",
    "independent-tasks-run-in-parallel",
    "independent-verification-and-acceptance",
    "dependent-task-waited-for-its-group",
    "transient-failure-not-retried-without-consent",
    "consented-retry-succeeds",
    "exact-byte-publication",
    "financial-reconciliation",
    "activity-archived-signed-and-owner-readable",
    "orderly-stop-without-plaintext-credentials",
    "altered-activity-evidence-detected",
    "activity-history-migrated-by-owner-approval",
    "key-rotated-and-older-backup-restored",
    "separated-recovery-drill-measured",
];

/// What the run measured. No identifier, path, credential or output.
pub struct Report {
    pub stages: Vec<(&'static str, u128)>,
    /// `VmHWM` of the service process just before its orderly stop.
    pub service_peak_rss_kib: u64,
    pub drill: Drill,
}
/// The separated recovery drill: restore from a backup copy and a kit copy kept in two
/// other local directories. Local directories are not off-host custody.
#[derive(Clone, Copy, Default)]
pub struct Drill {
    /// Age of the restored backup when the restore began (recovery point, seconds).
    pub recovery_point_seconds: u64,
    /// From empty data and key directories to a verified, held restore (milliseconds).
    pub recovery_time_millis: u128,
}
/// The stage that failed. `detail` may quote the fixture and is never reported.
pub struct Failure {
    pub stage: &'static str,
    pub detail: String,
}
pub struct Inputs<'a> {
    pub binary: &'a Path,
    /// Packaged browser assets; a minimal fixture when absent.
    pub web: Option<&'a Path>,
    /// Throwaway RSA key for the simulated GitHub App; generated when absent.
    pub app_key: Option<PathBuf>,
    pub require_no_network: bool,
}
type Outcome<T> = Result<T, String>;
macro_rules! ensure {
    ($cond:expr, $($arg:tt)+) => {
        if !$cond {
            return Err(format!($($arg)+));
        }
    };
}
fn failed<E: std::fmt::Display>(context: &'static str) -> impl Fn(E) -> String {
    move |e| format!("{context}: {e}")
}

const PASSWORD: &str = "offline-unique-human-password";
const EMAIL: &str = "owner@example.test";
const PROJECT: &str = "project-o";
const BASE: &str = "/api/control/v1/projects/project-o";
const PROVIDER_KEY: &str = "offline-installed-provider-key";
/// The TLS provider of the controller; deprecated only for lacking post-quantum key exchange.
#[allow(deprecated)]
fn tls_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}
const SMTP_SECRET: &str = "offline-synthetic-smtp-credential";
const MAIL_PROVIDER: &str = "offline-smtp";

fn csrf(v: &Value) -> String {
    v["csrf"].as_str().unwrap_or_default().to_owned()
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn private(path: &Path, bytes: &[u8]) -> Outcome<()> {
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .map_err(failed("fixture file"))?;
    f.write_all(bytes).map_err(failed("fixture file"))?;
    f.sync_all().map_err(failed("fixture file"))
}
fn command(binary: &Path) -> Command {
    let mut c = Command::new(binary);
    c.env_clear().env("PATH", "/usr/bin:/bin");
    c
}
/// One host command. Output is JSON or plain text.
fn host(binary: &Path, args: &[&str], input: &[u8]) -> Outcome<Vec<u8>> {
    let mut child = command(binary)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed("host command"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let out = child.wait_with_output().map_err(failed("host command"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!(
            "{}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}
fn host_json(binary: &Path, args: &[&str], input: &Value) -> Outcome<Value> {
    let input = serde_json::to_vec(input).map_err(failed("input"))?;
    serde_json::from_slice(&host(binary, args, &input)?).map_err(failed("host output"))
}
fn app_key(root: &Path, supplied: Option<&Path>) -> Outcome<String> {
    let path = match supplied {
        Some(path) => path.to_owned(),
        None => {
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
                .map_err(failed("openssl"))?;
            ensure!(status.success(), "key generation failed");
            path
        }
    };
    let pem = fs::read_to_string(path).map_err(failed("app key"))?;
    Ok(pem.lines().filter(|l| !l.starts_with("-----")).collect())
}

struct Browser {
    client: reqwest::Client,
    base: String,
    cookies: BTreeMap<String, String>,
    csrf: String,
}
impl Browser {
    async fn send(
        &mut self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Outcome<(u16, Value)> {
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
                .body(serde_json::to_vec(&v).map_err(failed("body"))?);
        }
        let response = request.send().await.map_err(failed("request"))?;
        for v in response.headers().get_all("set-cookie") {
            let pair = v.to_str().map_err(failed("cookie"))?.split(';').next();
            if let Some((k, v)) = pair.and_then(|p| p.split_once('=')) {
                self.cookies.insert(k.to_owned(), v.to_owned());
            }
        }
        let status = response.status().as_u16();
        let body = response.bytes().await.map_err(failed("response"))?;
        Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }
    async fn get(&mut self, path: &str) -> Outcome<Value> {
        let (status, v) = self.send(Method::GET, path, None).await?;
        ensure!(status == 200, "{path}: {status} {v}");
        Ok(v)
    }
    async fn post(&mut self, path: &str, body: Value) -> Outcome<Value> {
        let (status, v) = self.send(Method::POST, path, Some(body)).await?;
        ensure!(status == 200, "{path}: {status} {v}");
        Ok(v)
    }
    /// The panel's exact-action ceremony with a fresh password proof.
    async fn ceremony(&mut self, path: &str, proposal: Value) -> Outcome<()> {
        let prepared = self
            .post(path, json!({"stage":"prepare","proposal":proposal}))
            .await?;
        let action = prepared["action"].clone();
        self.post(path, json!({"stage":"password","proposal":proposal,"action":action,"password":PASSWORD,"totp":null}))
            .await?;
        self.post(
            path,
            json!({"stage":"execute","proposal":proposal,"action":action}),
        )
        .await?;
        Ok(())
    }
    async fn consent(&mut self, path: &str, prepare: Value) -> Outcome<()> {
        self.consent_at(BASE, path, prepare).await
    }
    async fn consent_at(&mut self, base: &str, path: &str, prepare: Value) -> Outcome<()> {
        let path = format!("{base}/connections/{path}");
        let prepared = self.post(&format!("{path}/prepare"), prepare).await?;
        self.ceremony(
            &path,
            json!({"proposal":prepared["proposal"],"digest":prepared["digest"],"confirm":true}),
        )
        .await
    }
}

/// The installed service; killed if the run fails.
struct Service(Child);
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Installation<'a> {
    binary: &'a Path,
    root: tempfile::TempDir,
    config: String,
    origin: String,
    listen: std::net::SocketAddr,
    root_certificate: rustls::pki_types::CertificateDer<'static>,
    issuer: ring::signature::Ed25519KeyPair,
    mail: Mail,
}
/// RC-09 offline mail receiver: a loopback implicit-TLS SMTP endpoint with its own
/// trust anchor, and the signer that stands in for an independent delivery provider.
struct Mail {
    listen: std::net::SocketAddr,
    certificate: rustls::pki_types::CertificateDer<'static>,
    key: Vec<u8>,
    signer: ring::signature::Ed25519KeyPair,
}
/// What the receiver saw of one message. The code is a fixture secret.
struct Delivered {
    operation: String,
    commitment: String,
    code: String,
}
impl<'a> Installation<'a> {
    /// Directories and configuration only; every state change is a host command.
    fn new(inputs: &Inputs<'a>) -> Outcome<Self> {
        Self::new_on(inputs, None)
    }
    /// As `new`, on a chosen loopback port instead of a free one.
    fn new_on(inputs: &Inputs<'a>, port: Option<u16>) -> Outcome<Self> {
        let root = tempfile::tempdir().map_err(failed("fixture"))?;
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700))
            .map_err(failed("fixture"))?;
        let path = |s: &str| root.path().join(s);
        let text = |p: &Path| {
            p.to_str()
                .map(str::to_owned)
                .ok_or_else(|| "path".to_owned())
        };
        for name in [
            "data",
            "keys",
            "scratch",
            "web",
            "backups",
            "backup-keys",
            "config",
            "activity",
            "checkpoints",
            "activity-b",
            "checkpoints-b",
            "signing",
            "kit",
            "restored-data",
            "restored-keys",
            "drill-backups",
            "drill-kit",
            "drill-data",
            "drill-keys",
        ] {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(path(name))
                .map_err(failed("fixture"))?;
        }
        let random = ring::rand::SystemRandom::new();
        let pkcs8 =
            ring::signature::Ed25519KeyPair::generate_pkcs8(&random).map_err(failed("issuer"))?;
        let issuer = ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
            .map_err(failed("issuer"))?;
        private(&path("config/enrollment.pub"), issuer.public_key().as_ref())?;
        let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
            .map_err(failed("certificate"))?;
        private(&path("config/leaf.der"), certificate.cert.der())?;
        private(
            &path("config/tls.der"),
            &certificate.signing_key.serialize_der(),
        )?;
        let mail_certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
            .map_err(failed("mail certificate"))?;
        private(&path("config/mail-ca.der"), mail_certificate.cert.der())?;
        private(&path("config/smtp.secret"), SMTP_SECRET.as_bytes())?;
        let pkcs8 =
            ring::signature::Ed25519KeyPair::generate_pkcs8(&random).map_err(failed("delivery"))?;
        let delivery = ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
            .map_err(failed("delivery"))?;
        private(&path("config/delivery.pub"), delivery.public_key().as_ref())?;
        let smtp = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map_err(failed("port"))?;
        let web = path("web");
        if let Some(packaged) = inputs.web {
            for entry in fs::read_dir(packaged).map_err(failed("assets"))? {
                let entry = entry.map_err(failed("assets"))?;
                let bytes = fs::read(entry.path()).map_err(failed("assets"))?;
                private(&web.join(entry.file_name()), &bytes)?;
            }
        } else {
            // The ADR 0051 shape: one SRI-pinned entry and stylesheet.
            let (app, css) = (b"void 0;", b"html{}");
            let sri = STANDARD.encode(sha2::Sha384::digest(app));
            let css_sri = STANDARD.encode(sha2::Sha384::digest(css));
            let html = format!(
                "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src &#39;none&#39;; script-src &#39;self&#39;; style-src &#39;self&#39;; style-src-attr &#39;none&#39;; font-src &#39;self&#39;; connect-src &#39;self&#39;; object-src &#39;none&#39;\"><link rel=\"stylesheet\" href=\"/app.fixture.css\" integrity=\"sha384-{css_sri}\"><script src=\"/app.fixture.js\" integrity=\"sha384-{sri}\"></script>"
            );
            for (name, bytes) in [
                ("index.html", html.as_bytes()),
                ("app.fixture.js", app.as_slice()),
                ("app.fixture.css", css.as_slice()),
                ("sw.js", b"void 0;"),
                ("manifest.webmanifest", b"{}"),
            ] {
                private(&web.join(name), bytes)?;
            }
        }
        let digest = host(inputs.binary, &["asset-digest", &text(&web)?], b"")?;
        let key = path("backup-keys/backup.key");
        host(inputs.binary, &["generate-secret", &text(&key)?], b"")?;
        let (seed, public) = (path("signing/activity.seed"), path("config/activity.pub"));
        let activity = host(
            inputs.binary,
            &["generate-activity-key", &text(&seed)?, &text(&public)?],
            b"",
        )?;
        // A free loopback port unless one is chosen; the service binds it itself.
        let listen = std::net::TcpListener::bind(("127.0.0.1", port.unwrap_or(0)))
            .and_then(|l| l.local_addr())
            .map_err(failed("port"))?;
        let origin = format!("https://localhost:{}", listen.port());
        let value = json!({
            "version":1,
            "service_uid":rustix::process::geteuid().as_raw(),
            "database":path("data/controller.sqlite"),
            "custody":path("keys"),
            "scratch":path("scratch"),
            "assets":web,
            "asset_sha256":String::from_utf8_lossy(&digest).trim(),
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
            "activity":{
                "archive":path("activity"),
                "checkpoints":path("checkpoints"),
                "public_key":public,
                "public_key_sha256":String::from_utf8_lossy(&activity).trim(),
                "targets":[{"id":"secondary","archive":path("activity-b"),"checkpoints":path("checkpoints-b")}],
            },
            "offline_validation":true,
            "offline_email":{
                "smtp":{
                    "host":"localhost",
                    "port":smtp.port(),
                    "username":"offline-sender",
                    "sender":"control@example.test",
                    "credential_file":path("config/smtp.secret"),
                    "delivery_public_key":path("config/delivery.pub"),
                    "delivery_key_sha256":hex(&Sha256::digest(delivery.public_key().as_ref())),
                    "provider_id":MAIL_PROVIDER,
                },
                "ca_certificate":path("config/mail-ca.der"),
            },
        });
        let config = path("config/deployment.json");
        private(
            &config,
            &serde_json::to_vec(&value).map_err(failed("configuration"))?,
        )?;
        Ok(Self {
            binary: inputs.binary,
            config: text(&config)?,
            origin,
            listen,
            root_certificate: certificate.cert.der().clone(),
            issuer,
            mail: Mail {
                listen: smtp,
                certificate: mail_certificate.cert.der().clone(),
                key: mail_certificate.signing_key.serialize_der(),
                signer: delivery,
            },
            root,
        })
    }
    /// Setup, project and the signed synthetic first human; returns its identifier
    /// and the installation identifier.
    fn enroll(&self) -> Outcome<(String, String)> {
        self.enroll_with(&[])
    }
    /// As `enroll`, with further simulated projects. Project intake is refused
    /// after the first human enrollment, so they are created here.
    fn enroll_with(&self, extra: &[&str]) -> Outcome<(String, String)> {
        let (b, c) = (self.binary, self.config.as_str());
        let setup: Value = serde_json::from_slice(&host(b, &["prepare-setup", c], b"")?)
            .map_err(failed("setup"))?;
        host(
            b,
            &["initialize", c],
            &serde_json::to_vec(&json!({"request":setup["id"],"sha256":setup["sha256"]}))
                .map_err(failed("setup"))?,
        )?;
        // Project and simulated ceiling precede the first human.
        let project = serde_json::to_vec(&json!({"project":PROJECT,"ceiling_minor":100}))
            .map_err(failed("project"))?;
        host(b, &["offline-project-intake", c], &project)?;
        ensure!(
            host(b, &["offline-project-intake", c], &project).is_err(),
            "repeated project intake"
        );
        for other in extra {
            let project = serde_json::to_vec(&json!({"project":other,"ceiling_minor":100}))
                .map_err(failed("project"))?;
            host(b, &["offline-project-intake", c], &project)?;
        }
        let request = host_json(
            b,
            &["prepare-human", c],
            &json!({"spec":{"email":EMAIL,"methods":["password","verified_email"],"email_login":true},"password":PASSWORD}),
        )?;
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
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(failed("clock"))?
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
        message.extend(serde_json::to_vec(&statement).map_err(failed("statement"))?);
        let signature = STANDARD.encode(self.issuer.sign(&message).as_ref());
        let proof = self.root.path().join("config/proof.json");
        private(
            &proof,
            &serde_json::to_vec(&json!({"statement":statement,"signature":signature}))
                .map_err(failed("proof"))?,
        )?;
        let out = host(
            b,
            &["enroll-human", c, proof.to_str().unwrap_or_default()],
            PASSWORD.as_bytes(),
        )?;
        let human = String::from_utf8_lossy(&out)
            .trim()
            .strip_prefix("enrolled human ")
            .map(str::to_owned)
            .ok_or_else(|| "enrollment output".to_owned())?;
        Ok((human, text(&request["payload"]["installation"])))
    }
    fn serve(&self) -> Outcome<Service> {
        command(self.binary)
            .env("TMPDIR", std::env::temp_dir())
            .args(["serve", &self.config])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map(Service)
            .map_err(failed("service"))
    }
    async fn login(&self) -> Outcome<Browser> {
        let mut b = self.browser().await?;
        b.post(
            "/api/control/v1/auth/password",
            json!({"email":EMAIL,"password":PASSWORD}),
        )
        .await?;
        b.csrf = csrf(&b.get("/api/control/v1/auth/session").await?);
        Ok(b)
    }
    /// A signed-out browser holding the context's CSRF token.
    async fn browser(&self) -> Outcome<Browser> {
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(self.root_certificate.clone())
            .map_err(failed("certificate"))?;
        let tls = rustls::ClientConfig::builder_with_provider(tls_provider().into())
            .with_safe_default_protocol_versions()
            .map_err(failed("tls"))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut b = Browser {
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(10))
                .tls_backend_preconfigured(tls)
                .build()
                .map_err(failed("client"))?,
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
        let context = b.get("/api/control/v1/auth/context").await?;
        ensure!(
            context["email"] == true,
            "email sign-in unavailable: {context}"
        );
        b.csrf = csrf(&context);
        Ok(b)
    }
    async fn database(&self) -> Outcome<sqlx::SqlitePool> {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(self.root.path().join("data/controller.sqlite"))
            .read_only(true);
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .map_err(failed("database"))
    }
}
/// Closes the only connection itself. `Pool::close` alone can return while a connection
/// that was just handed back is still open: it then sits idle in the closed pool. This
/// process later reads the database files directly, which drops the POSIX locks of such a
/// connection, and the next open here would reuse its outdated view of the log.
async fn close(db: sqlx::SqlitePool) -> Outcome<()> {
    let connection = db.acquire().await.map_err(failed("database"))?;
    connection.close().await.map_err(failed("database"))?;
    db.close().await;
    ensure!(db.size() == 0, "database still open");
    Ok(())
}
async fn wait(db: &sqlx::SqlitePool, sql: &'static str, expected: i64) -> Outcome<()> {
    let mut n = -1;
    for _ in 0..900 {
        n = sqlx::query_scalar(sql).fetch_one(db).await.unwrap_or(-1);
        if n == expected {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!("{sql}: {n}, expected {expected}"))
}
async fn now(db: &sqlx::SqlitePool, rows: &[(&'static str, i64)]) -> Outcome<()> {
    for (sql, expected) in rows {
        let n: i64 = sqlx::query_scalar(*sql)
            .fetch_one(db)
            .await
            .map_err(failed("query"))?;
        ensure!(n == *expected, "{sql}: {n}, expected {expected}");
    }
    Ok(())
}
/// Every route stays on loopback, so nothing in this run could reach another host.
fn no_network() -> Outcome<()> {
    let routes = fs::read_to_string("/proc/net/route").map_err(failed("routes"))?;
    ensure!(routes.lines().skip(1).count() == 0, "{routes}");
    // Absent when IPv6 is disabled; the interface is the last column.
    let routes = fs::read_to_string("/proc/net/ipv6_route").unwrap_or_default();
    ensure!(
        routes
            .lines()
            .all(|l| l.split_whitespace().last() == Some("lo")),
        "{routes}"
    );
    let external = std::net::SocketAddr::from(([192, 0, 2, 1], 443));
    let error = std::net::TcpStream::connect_timeout(&external, Duration::from_secs(2)).err();
    ensure!(
        error.map(|e| e.kind()) == Some(std::io::ErrorKind::NetworkUnreachable),
        "external address reachable"
    );
    Ok(())
}
fn peak_rss_kib(pid: u32) -> u64 {
    fs::read_to_string(format!("/proc/{pid}/status"))
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|l| l.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

struct Progress {
    done: Vec<(&'static str, u128)>,
    started: Instant,
}
impl Progress {
    fn current(&self) -> &'static str {
        STAGES.get(self.done.len()).copied().unwrap_or("complete")
    }
    fn pass(&mut self, stage: &'static str) -> Outcome<()> {
        ensure!(self.current() == stage, "stage order: {stage}");
        self.done.push((stage, self.started.elapsed().as_millis()));
        self.started = Instant::now();
        Ok(())
    }
}
/// Local preview, not release evidence: the journey's own installation, intakes,
/// consents, plan activation and simulated execution, after which the service stays
/// up on `https://localhost:PORT` for a person to sign in. Everything external is
/// simulated as in the journey; nothing here can spend or reach another host.
#[cfg_attr(test, allow(dead_code))]
pub async fn demo(inputs: &Inputs<'_>, port: u16, goal: &str) -> Outcome<()> {
    let say = |line: &str| eprintln!("demo: {line}");
    // A second project without a plan, where a new plan can be requested.
    const SECOND: &str = "project-n";
    let second_base = format!("/api/control/v1/projects/{SECOND}");
    let i = Installation::new_on(inputs, Some(port))?;
    let (human, _) = i.enroll_with(&[SECOND])?;
    say("installed from empty disk; first Owner enrolled");
    let (b, c) = (inputs.binary, i.config.as_str());
    let intake = |name: &str, body: Value| host_json(b, &[name, c], &body);
    let binding = intake(
        "prepare-binding",
        json!({"project":PROJECT,"human":human,"legacy":"offline-project-owner"}),
    )?;
    let draft = intake(
        "offline-provider-intake",
        json!({"project":PROJECT,"request":"intake-provider","secret":PROVIDER_KEY}),
    )?;
    let accounts = intake(
        "offline-aws-intake",
        json!({"project":PROJECT,"request":"intake-aws"}),
    )?;
    let repository = intake(
        "offline-git-intake",
        json!({"project":PROJECT,"request":"intake-git","pkcs8":app_key(i.root.path(), inputs.app_key.as_deref())?}),
    )?;
    let accounts = accounts.as_array().ok_or("account list")?.clone();
    let second_binding = intake(
        "prepare-binding",
        json!({"project":SECOND,"human":human,"legacy":"offline-project-owner"}),
    )?;
    let second_draft = intake(
        "offline-provider-intake",
        json!({"project":SECOND,"request":"intake-provider-n","secret":PROVIDER_KEY}),
    )?;
    let mut service = i.serve()?;
    let mut owner = i.login().await?;
    owner
        .post(
            "/api/control/v1/auth/project-binding",
            json!({"approval":binding["id"],"confirm":true}),
        )
        .await?;
    owner
        .consent(
            "provider",
            json!({"change":{"operation":"enroll","draft":draft},"confirm":true}),
        )
        .await?;
    owner
        .post(
            &format!("{BASE}/connections/provider/verify"),
            json!({"connection":"offline-connection","expectedVersion":1,"evidence":"offline-evidence-1"}),
        )
        .await?;
    owner
        .consent(
            "github/repository",
            json!({"binding":repository,"confirm":true}),
        )
        .await?;
    owner
        .post(
            "/api/control/v1/auth/project-binding",
            json!({"approval":second_binding["id"],"confirm":true}),
        )
        .await?;
    owner
        .consent_at(
            &second_base,
            "provider",
            // The connection is installation-wide; the second project gets a
            // grant. The first verification moved the connection to version 2.
            json!({"change":{"operation":"grant","expected_grant_version":0,"connection":"offline-connection","expected_version":2,"credential":second_draft["credential"]},"confirm":true}),
        )
        .await?;
    owner
        .post(
            &format!("{second_base}/connections/provider/verify"),
            json!({"connection":"offline-connection","expectedVersion":2,"evidence":"offline-evidence-2"}),
        )
        .await?;
    say("simulated model, GitHub and AWS connections consented by the Owner");
    let plan = owner
        .post(
            &format!("{BASE}/plan/draft"),
            json!({"goal":goal,"confirm":true}),
        )
        .await?;
    owner
        .ceremony(
            &format!("{BASE}/plan/activation"),
            json!({"planId":"main","version":1,"fingerprint":plan["fingerprint"],"confirm":true}),
        )
        .await?;
    say("plan drafted and activated through the exact-action ceremony");
    let db = i.database().await?;
    let consent_to = |prefix: &'static str| {
        accounts
            .iter()
            .filter(move |a| {
                a["account_ref"]
                    .as_str()
                    .is_some_and(|s| s.starts_with(prefix))
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    for account in consent_to("offline-aws-") {
        owner
            .consent("aws/account", json!({"enrollment":account,"confirm":true}))
            .await?;
    }
    wait(
        &db,
        "SELECT count(*) FROM worker_sessions WHERE json_extract(state,'$.phase')='ResultReceived'",
        2,
    )
    .await?;
    say("two independent tasks ran in parallel on simulated workers");
    for account in consent_to("offline-verifier-") {
        owner
            .consent("aws/account", json!({"enrollment":account,"confirm":true}))
            .await?;
    }
    wait(&db, "SELECT count(*) FROM attempt_recovery", 1).await?;
    say("independent verification accepted them; the dependent task failed once");
    for account in consent_to("offline-retry-") {
        owner
            .consent("aws/account", json!({"enrollment":account,"confirm":true}))
            .await?;
    }
    wait(&db, "SELECT count(*) FROM task_acceptances", 4).await?;
    wait(
        &db,
        "SELECT count(*) FROM git_publication_events WHERE kind='pr_created'",
        2,
    )
    .await?;
    say("the consented retry succeeded; results published as simulated pull requests");
    println!(
        "\nRolvya local demo is running.\n  Open:     {}\n  Email:    {EMAIL}\n  Password: {PASSWORD}\n  Projects: {PROJECT} (finished plan), {SECOND} (no plan yet: request one)\nThe certificate is self-signed for localhost: accept the browser warning.\nModel, AWS, GitHub and charges are simulated; nothing can spend or reach another host.\nStop with Ctrl-C.",
        i.origin
    );
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if let Ok(Some(status)) = service.0.try_wait() {
            return Err(format!("service stopped: {status}"));
        }
    }
}

pub async fn run(inputs: &Inputs<'_>) -> Result<Report, Failure> {
    let mut progress = Progress {
        done: Vec::new(),
        started: Instant::now(),
    };
    match journey(inputs, &mut progress).await {
        Ok((service_peak_rss_kib, drill)) if progress.done.len() == STAGES.len() => Ok(Report {
            stages: progress.done,
            service_peak_rss_kib,
            drill,
        }),
        Ok(_) => Err(Failure {
            stage: progress.current(),
            detail: "incomplete run".into(),
        }),
        Err(detail) => Err(Failure {
            stage: progress.current(),
            detail,
        }),
    }
}
async fn journey(inputs: &Inputs<'_>, p: &mut Progress) -> Outcome<(u64, Drill)> {
    if inputs.require_no_network {
        no_network()?;
    }
    let i = Installation::new(inputs)?;
    let (human, installation) = i.enroll()?;
    p.pass("installation-from-empty-disk")?;
    let (b, c) = (inputs.binary, i.config.as_str());
    let intake = |name: &str, body: Value| host_json(b, &[name, c], &body);
    // Simulated credentials, all on the host.
    let binding = intake(
        "prepare-binding",
        json!({"project":PROJECT,"human":human,"legacy":"offline-project-owner"}),
    )?;
    let draft = intake(
        "offline-provider-intake",
        json!({"project":PROJECT,"request":"intake-provider","secret":PROVIDER_KEY}),
    )?;
    let accounts = intake(
        "offline-aws-intake",
        json!({"project":PROJECT,"request":"intake-aws"}),
    )?;
    let repository = intake(
        "offline-git-intake",
        json!({"project":PROJECT,"request":"intake-git","pkcs8":app_key(i.root.path(), inputs.app_key.as_deref())?}),
    )?;
    let accounts = accounts.as_array().ok_or("account list")?;
    let retry = |a: &&Value| {
        a["account_ref"]
            .as_str()
            .is_some_and(|s| s.starts_with("offline-retry-"))
    };
    ensure!(
        accounts.len() == 6 && accounts.iter().filter(retry).count() == 1,
        "account enrollments"
    );
    p.pass("host-intakes")?;
    let mut service = i.serve()?;
    let mut owner = i.login().await?;
    owner
        .post(
            "/api/control/v1/auth/project-binding",
            json!({"approval":binding["id"],"confirm":true}),
        )
        .await?;
    p.pass("password-login-and-binding")?;
    email_sign_in(&i, &installation).await?;
    p.pass("email-sign-in-after-signed-offline-delivery")?;
    let goal = json!({"goal":"Installed offline goal","confirm":true});
    let draft_path = format!("{BASE}/plan/draft");
    let (refused, _) = owner
        .send(Method::POST, &draft_path, Some(goal.clone()))
        .await?;
    ensure!(refused == 503, "no verified model provider, yet {refused}");
    p.pass("planning-denied-before-verified-provider")?;
    // Owner consents in the browser; every one is an exact action.
    owner
        .consent(
            "provider",
            json!({"change":{"operation":"enroll","draft":draft},"confirm":true}),
        )
        .await?;
    owner
        .post(
            &format!("{BASE}/connections/provider/verify"),
            json!({"connection":"offline-connection","expectedVersion":1,"evidence":"offline-evidence-1"}),
        )
        .await?;
    owner
        .consent(
            "github/repository",
            json!({"binding":repository,"confirm":true}),
        )
        .await?;
    p.pass("owner-consents")?;
    let plan = owner.post(&draft_path, goal).await?;
    owner
        .ceremony(
            &format!("{BASE}/plan/activation"),
            json!({"planId":"main","version":1,"fingerprint":plan["fingerprint"],"confirm":true}),
        )
        .await?;
    let db = i.database().await?;
    now(
        &db,
        &[
            ("SELECT count(*) FROM plan_versions WHERE state='active'", 1),
            ("SELECT count(*) FROM tasks", 4),
            ("SELECT count(*) FROM task_attempts", 0),
            // No infrastructure consent exists yet, so nothing may start.
            ("SELECT count(*) FROM aws_launch_requests", 0),
        ],
    )
    .await?;
    p.pass("plan-draft-and-exact-activation")?;
    // Workers of the two independent tasks only: neither can be accepted yet.
    for account in accounts {
        if account["account_ref"]
            .as_str()
            .is_some_and(|s| s.starts_with("offline-aws-"))
        {
            owner
                .consent("aws/account", json!({"enrollment":account,"confirm":true}))
                .await?;
        }
    }
    wait(
        &db,
        "SELECT count(*) FROM worker_sessions WHERE json_extract(state,'$.phase')='ResultReceived'",
        2,
    )
    .await?;
    now(
        &db,
        &[
            (
                "SELECT count(*) FROM attempt_states WHERE state='admitted'",
                2,
            ),
            (
                "SELECT count(*) FROM task_attempts WHERE task_id IN ('task-a','task-b')",
                2,
            ),
            // The dependent task has no attempt while its group is open.
            (
                "SELECT count(*) FROM task_attempts WHERE task_id='task-c'",
                0,
            ),
            ("SELECT count(*) FROM task_acceptances", 0),
        ],
    )
    .await?;
    p.pass("independent-tasks-run-in-parallel")?;
    for account in accounts {
        if account["account_ref"]
            .as_str()
            .is_some_and(|s| s.starts_with("offline-verifier-"))
        {
            owner
                .consent("aws/account", json!({"enrollment":account,"confirm":true}))
                .await?;
        }
    }
    wait(
        &db,
        "SELECT count(*) FROM task_acceptances WHERE attempt_id IS NULL OR task_id IN ('task-a','task-b')",
        3,
    )
    .await?;
    now(
        &db,
        &[
            ("SELECT count(*) FROM coding_verifier_reports", 2),
            ("SELECT count(*) FROM coding_verifications", 2),
            ("SELECT count(*) FROM coding_decisions", 2),
        ],
    )
    .await?;
    p.pass("independent-verification-and-acceptance")?;
    wait(
        &db,
        "SELECT count(*) FROM task_attempts WHERE task_id='task-c'",
        1,
    )
    .await?;
    now(
        &db,
        &[(
            "SELECT count(*) FROM task_attempts c JOIN task_acceptances g USING(project_id) WHERE c.task_id='task-c' AND g.attempt_id IS NULL AND c.admission_event>g.event_sequence AND g.event_sequence>(SELECT max(event_sequence) FROM task_acceptances WHERE task_id IN ('task-a','task-b'))",
            1,
        )],
    )
    .await?;
    p.pass("dependent-task-waited-for-its-group")?;
    // Its first simulated worker fails transiently. Eligible, but not consented.
    wait(&db, "SELECT count(*) FROM attempt_recovery", 1).await?;
    wait(
        &db,
        "SELECT count(*) FROM attempt_recovery WHERE not_before<=unixepoch()",
        1,
    )
    .await?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    now(
        &db,
        &[
            ("SELECT count(*) FROM task_attempts WHERE task_id='task-c'", 1),
            (
                "SELECT count(*) FROM task_attempts JOIN attempt_states USING(project_id,attempt_id) WHERE task_id='task-c' AND state='fenced'",
                1,
            ),
            (
                "SELECT count(*) FROM task_acceptances WHERE task_id='task-c'",
                0,
            ),
        ],
    )
    .await?;
    p.pass("transient-failure-not-retried-without-consent")?;
    for account in accounts.iter().filter(retry) {
        owner
            .consent("aws/account", json!({"enrollment":account,"confirm":true}))
            .await?;
    }
    wait(&db, "SELECT count(*) FROM task_acceptances", 4).await?;
    now(
        &db,
        &[
            ("SELECT count(*) FROM task_attempts WHERE task_id='task-c'", 2),
            ("SELECT count(*) FROM task_attempts", 4),
            // The activated plan and its tasks did not change.
            ("SELECT count(*) FROM tasks", 4),
            ("SELECT count(*) FROM plan_versions", 1),
            (
                "SELECT count(DISTINCT json_extract(record,'$.workload.task_role')) FROM aws_launch_requests",
                6,
            ),
            (
                "SELECT count(*) FROM secret_events WHERE request_id LIKE 'planner-%'",
                1,
            ),
        ],
    )
    .await?;
    p.pass("consented-retry-succeeds")?;
    wait(
        &db,
        "SELECT count(*) FROM git_publication_events WHERE kind='pr_created'",
        2,
    )
    .await?;
    now(
        &db,
        &[
            // The publication carries exactly the verified result's bytes and tree.
            (
                "SELECT count(*) FROM git_publications g JOIN coding_artifacts a USING(project_id,attempt_id) WHERE json_extract(g.record,'$.change.coding.changes')=json_extract(CAST(a.content AS TEXT),'$.changes') AND json_extract(g.record,'$.change.coding.resulting_tree_sha256')=json_extract(CAST(a.content AS TEXT),'$.resulting_tree_sha256')",
                2,
            ),
            (
                "SELECT count(*) FROM coding_artifacts WHERE json_array_length(CAST(content AS TEXT),'$.changes')=1 AND ((CAST(content AS TEXT) LIKE '%src/alpha.txt%' AND CAST(content AS TEXT) LIKE '%alpha=11\\n%') OR (CAST(content AS TEXT) LIKE '%src/beta.txt%' AND CAST(content AS TEXT) LIKE '%beta=22\\n%'))",
                2,
            ),
            (
                "SELECT count(*) FROM git_publications WHERE target_ref LIKE 'refs/heads/rolvya/%'",
                2,
            ),
            (
                "SELECT count(*) FROM git_publication_events WHERE kind IN ('unknown','blocked','pr_unknown')",
                0,
            ),
        ],
    )
    .await?;
    p.pass("exact-byte-publication")?;
    // Simulated invoices closed every hold, the failed attempt's included.
    for (sql, expected) in [
        (
            "SELECT count(*) FROM provider_capacity_reservations WHERE state='released'",
            4,
        ),
        (
            "SELECT count(*) FROM financial_events WHERE kind='reconcile'",
            4,
        ),
        (
            "SELECT count(*) FROM provider_capacity_reservations WHERE state='held'",
            0,
        ),
    ] {
        wait(&db, sql, expected).await?;
    }
    p.pass("financial-reconciliation")?;
    // The host copies and signs the activity of the whole run while the service,
    // which has no signing key, serves it to the Owner after verification.
    let seed = i.root.path().join("signing/activity.seed");
    let archive = |seed: &Path| {
        host(
            b,
            &["archive-activity", c, seed.to_str().unwrap_or_default()],
            b"",
        )
    };
    archive(&seed)?;
    let verified = host(b, &["verify-activity", c], b"")?;
    let verified: Value = serde_json::from_slice(&verified).map_err(failed("verification"))?;
    ensure!(
        verified["verified"] == true
            && verified["independentlyProtected"] == false
            && verified["projects"][0]["entries"].as_u64() > Some(20),
        "{verified}"
    );
    let checkpoints = owner.get(&format!("{BASE}/activity-archive")).await?;
    ensure!(checkpoints["total"].as_u64() > Some(0), "{checkpoints}");
    for class in ["routine", "critical"] {
        let segment = owner
            .get(&format!("{BASE}/activity-archive/1/{class}"))
            .await?;
        ensure!(
            segment["entries"].as_array().is_some_and(|e| !e.is_empty()),
            "{class}"
        );
    }
    let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM activity_checkpoints")
        .fetch_one(&db)
        .await
        .map_err(failed("query"))?;
    ensure!(recorded > 0, "no recorded checkpoint");
    close(db).await?;
    p.pass("activity-archived-signed-and-owner-readable")?;
    // Orderly stop, and no plaintext credential anywhere on the data disk.
    let peak = peak_rss_kib(service.0.id());
    ensure!(peak > 0, "service memory unavailable");
    stop(&mut service)?;
    for entry in fs::read_dir(i.root.path().join("data")).map_err(failed("data"))? {
        let path = entry.map_err(failed("data"))?.path();
        let bytes = fs::read(path).map_err(failed("data"))?;
        for secret in [PROVIDER_KEY, PASSWORD] {
            ensure!(
                !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "plaintext credential on disk"
            );
        }
    }
    let readiness: Value =
        serde_json::from_slice(&host(b, &["readiness", c], b"")?).map_err(failed("readiness"))?;
    ensure!(
        readiness["billable_execution_allowed"] == false
            && readiness["activity_checkpoint"] == "recent",
        "{readiness}"
    );
    p.pass("orderly-stop-without-plaintext-credentials")?;
    // Altered evidence is reported, and no later run continues over it.
    for directory in ["activity", "checkpoints"] {
        let file = fs::read_dir(i.root.path().join(directory))
            .map_err(failed("evidence"))?
            .filter_map(|e| Some(e.ok()?.path()))
            .find(|f| {
                f.extension()
                    .is_some_and(|e| e == "segment" || e == "checkpoint")
            })
            .ok_or("no evidence")?;
        let saved = fs::read(&file).map_err(failed("evidence"))?;
        let altered = String::from_utf8_lossy(&saved).replacen("\"project-o\"", "\"project-x\"", 1);
        ensure!(altered.as_bytes() != saved, "nothing altered");
        fs::write(&file, altered).map_err(failed("evidence"))?;
        ensure!(
            host(b, &["verify-activity", c], b"").is_err(),
            "altered {directory} verified"
        );
        ensure!(
            directory != "checkpoints" || archive(&seed).is_err(),
            "archived over altered {directory}"
        );
        fs::write(&file, saved).map_err(failed("evidence"))?;
        host(b, &["verify-activity", c], b"")?;
    }
    p.pass("altered-activity-evidence-detected")?;
    migrate_history(&i).await?;
    p.pass("activity-history-migrated-by-owner-approval")?;
    let kit = rotate_and_restore(&i).await?;
    p.pass("key-rotated-and-older-backup-restored")?;
    let drill = recovery_drill(&i, &kit).await?;
    p.pass("separated-recovery-drill-measured")?;
    Ok((peak, drill))
}
/// The Owner approves copying the archive's history to another allowed target over
/// HTTPS; the host command copies and verifies it there, and the source stays.
async fn migrate_history(i: &Installation<'_>) -> Outcome<()> {
    let (b, c) = (i.binary, i.config.as_str());
    let evidence = || -> Outcome<Vec<(PathBuf, Vec<u8>)>> {
        let mut out = Vec::new();
        for directory in ["activity", "checkpoints"] {
            for entry in fs::read_dir(i.root.path().join(directory)).map_err(failed("evidence"))? {
                let path = entry.map_err(failed("evidence"))?.path();
                if path
                    .extension()
                    .is_some_and(|e| e == "segment" || e == "checkpoint")
                {
                    let bytes = fs::read(&path).map_err(failed("evidence"))?;
                    out.push((path, bytes));
                }
            }
        }
        out.sort();
        Ok(out)
    };
    let migrate = || -> Outcome<Value> {
        serde_json::from_slice(&host(b, &["migrate-activity", c], b"")?)
            .map_err(failed("migration"))
    };
    let source = evidence()?;
    let mut service = i.serve()?;
    let mut owner = i.login().await?;
    let prepared = owner
        .post(
            &format!("{BASE}/activity-storage/prepare"),
            json!({"request":{"kind":"migration","target":"secondary"},"confirm":true}),
        )
        .await?;
    let objects = prepared["manifest"]["objects"].as_u64().unwrap_or(0);
    ensure!(
        objects as usize == source.len() && prepared["manifest"]["ceiling"] == 0,
        "{prepared}"
    );
    ensure!(migrate()? == json!([]), "copied without Owner consent");
    owner
        .ceremony(
            &format!("{BASE}/activity-storage"),
            json!({"proposal":prepared["proposal"],"digest":prepared["digest"],"confirm":true}),
        )
        .await?;
    let report = migrate()?;
    ensure!(
        report[0]["state"] == "completed_verified" && report[0]["verified"] == objects,
        "{report}"
    );
    let status = owner.get(&format!("{BASE}/activity-storage")).await?;
    ensure!(
        status["home"] == "secondary"
            && status["migrations"][0]["state"] == "completed_verified"
            && status["migrations"][0]["sourceDeleted"] == false,
        "{status}"
    );
    let checkpoints = owner.get(&format!("{BASE}/activity-archive")).await?;
    ensure!(checkpoints["total"].as_u64() > Some(0), "{checkpoints}");
    stop(&mut service)?;
    host(b, &["verify-activity", c], b"")?;
    ensure!(evidence()? == source, "source changed");
    Ok(())
}
/// Host commands only, with the service stopped: a key rotation that needs a verified
/// kit, an ordinary start under the new key, and the restore of a backup made before
/// the rotation with a kit made during it.
async fn rotate_and_restore(i: &Installation<'_>) -> Outcome<Kit> {
    let (b, c) = (i.binary, i.config.as_str());
    let path = |s: &str| i.root.path().join(s);
    let text = |p: &Path| p.to_str().unwrap_or_default().to_owned();
    let rotate = |step: &str| -> Outcome<Value> {
        let r: Value = serde_json::from_slice(&host(b, &["prepare-key-rotation", c, step], b"")?)
            .map_err(failed("rotation"))?;
        host_json(
            b,
            &["rotate-key", c],
            &json!({"request":r["id"],"sha256":r["sha256"]}),
        )
    };
    let backup: Value = serde_json::from_slice(&host(b, &["backup", c, "daily"], b"")?)
        .map_err(failed("backup"))?;
    let wrapped = async |version: i64| -> Outcome<i64> {
        let db = i.database().await?;
        let n = sqlx::query_scalar("SELECT count(*) FROM secret_versions WHERE wrap_key_version=?")
            .bind(version)
            .fetch_one(&db)
            .await
            .map_err(failed("query"));
        close(db).await?;
        n
    };
    let records = wrapped(1).await?;
    ensure!(records > 0, "no encrypted record");
    rotate("stage")?;
    ensure!(rotate("activate").is_err(), "activated without a kit");
    let secret = path("signing/recovery.secret");
    host(b, &["generate-secret", &text(&secret)], b"")?;
    let secret = fs::read(secret).map_err(failed("secret"))?;
    let kit = text(&path("kit/emergency.rvkit"));
    host(b, &["export-kit", c, &kit], &secret)?;
    let receipt = rotate("activate")?;
    ensure!(
        receipt["key_version"] == 2
            && receipt["rewrapped"].as_i64() >= Some(records)
            && receipt["log_truncated"] == true,
        "{receipt}"
    );
    ensure!(
        wrapped(1).await? == 0 && wrapped(2).await? == records,
        "records not moved"
    );
    // An ordinary start reads the new key without any approval or recovery secret.
    let mut service = i.serve()?;
    i.login()
        .await?
        .get(&format!("{BASE}/activity-archive"))
        .await?;
    stop(&mut service)?;
    let mut restored: Value =
        serde_json::from_slice(&fs::read(&i.config).map_err(failed("configuration"))?)
            .map_err(failed("configuration"))?;
    restored["database"] = json!(path("restored-data/controller.sqlite"));
    restored["custody"] = json!(path("restored-keys"));
    let target = path("config/restored.json");
    private(
        &target,
        &serde_json::to_vec(&restored).map_err(failed("configuration"))?,
    )?;
    let target = text(&target);
    let id = backup["id"].as_str().ok_or("backup identifier")?;
    host(
        b,
        &["restore-db", &target, &text(&path("backups")), id],
        b"",
    )?;
    ensure!(
        host(b, &["recover-key", &target, &kit], &[0; 32]).is_err(),
        "recovered with another secret"
    );
    let recovered: Value =
        serde_json::from_slice(&host(b, &["recover-key", &target, &kit], &secret)?)
            .map_err(failed("recovery"))?;
    ensure!(recovered["key_recovered"] == true, "{recovered}");
    let readiness: Value = serde_json::from_slice(&host(b, &["readiness", &target], b"")?)
        .map_err(failed("readiness"))?;
    ensure!(
        readiness["controller_key_loaded"] == true
            && readiness["external_reconciliation_required"] == true
            && readiness["billable_execution_allowed"] == false,
        "{readiness}"
    );
    Ok(Kit {
        path: path("kit/emergency.rvkit"),
        secret,
    })
}
/// The verified emergency kit and its recovery secret, as the Owner holds them.
struct Kit {
    path: PathBuf,
    secret: Vec<u8>,
}
/// A recovery drill from copies kept apart: the backup copy in one directory and the
/// kit in another, never beside it. It restores into empty data and key directories,
/// measures the recovery point and time, and leaves every restore hold in place.
async fn recovery_drill(i: &Installation<'_>, kit: &Kit) -> Outcome<Drill> {
    let (b, c) = (i.binary, i.config.as_str());
    let path = |s: &str| i.root.path().join(s);
    let text = |p: &Path| p.to_str().unwrap_or_default().to_owned();
    let backup: Value = serde_json::from_slice(&host(b, &["backup", c, "frequent"], b"")?)
        .map_err(failed("backup"))?;
    let taken = Instant::now();
    let id = backup["id"].as_str().ok_or("backup identifier")?;
    let copy = |from: &Path, to: &Path, name: Option<&str>| -> Outcome<usize> {
        let mut n = 0;
        for entry in fs::read_dir(from).map_err(failed("copy"))? {
            let entry = entry.map_err(failed("copy"))?;
            let file = entry.file_name();
            if name.is_some_and(|name| !file.to_string_lossy().contains(name)) {
                continue;
            }
            let bytes = fs::read(entry.path()).map_err(failed("copy"))?;
            private(&to.join(&file), &bytes)?;
            n += 1;
        }
        Ok(n)
    };
    ensure!(
        copy(&path("backups"), &path("drill-backups"), Some(id))? > 0,
        "backup copy"
    );
    let drill_kit = path("drill-kit/emergency.rvkit");
    private(&drill_kit, &fs::read(&kit.path).map_err(failed("kit"))?)?;
    // Neither copy holds the other's material.
    for entry in fs::read_dir(path("drill-backups")).map_err(failed("copy"))? {
        let bytes = fs::read(entry.map_err(failed("copy"))?.path()).map_err(failed("copy"))?;
        ensure!(
            !bytes
                .windows(kit.secret.len())
                .any(|w| w == kit.secret.as_slice()),
            "recovery secret beside the backup"
        );
    }
    let mut drill: Value =
        serde_json::from_slice(&fs::read(&i.config).map_err(failed("configuration"))?)
            .map_err(failed("configuration"))?;
    drill["database"] = json!(path("drill-data/controller.sqlite"));
    drill["custody"] = json!(path("drill-keys"));
    let target = path("config/drill.json");
    private(
        &target,
        &serde_json::to_vec(&drill).map_err(failed("configuration"))?,
    )?;
    let target = text(&target);
    let recovery_point_seconds = taken.elapsed().as_secs();
    let started = Instant::now();
    host(
        b,
        &["restore-db", &target, &text(&path("drill-backups")), id],
        b"",
    )?;
    let recovered: Value = serde_json::from_slice(&host(
        b,
        &["recover-key", &target, &text(&drill_kit)],
        &kit.secret,
    )?)
    .map_err(failed("recovery"))?;
    ensure!(recovered["key_recovered"] == true, "{recovered}");
    let readiness: Value = serde_json::from_slice(&host(b, &["readiness", &target], b"")?)
        .map_err(failed("readiness"))?;
    let recovery_time_millis = started.elapsed().as_millis();
    ensure!(
        readiness["controller_key_loaded"] == true
            && readiness["restore_last_verified"] == true
            && readiness["external_reconciliation_required"] == true
            && readiness["billable_execution_allowed"] == false,
        "{readiness}"
    );
    Ok(Drill {
        recovery_point_seconds,
        recovery_time_millis,
    })
}
/// The Owner signs in with the code the offline receiver got, but only after the
/// receiver's signed delivery statement is recorded on the host.
async fn email_sign_in(i: &Installation<'_>, installation: &str) -> Outcome<()> {
    let (b, c) = (i.binary, i.config.as_str());
    let mut visitor = i.browser().await?;
    let receiver = i.mail.expect().await?;
    let pending = visitor
        .post(
            "/api/control/v1/auth/email",
            json!({"email":EMAIL,"kind":"otp"}),
        )
        .await?;
    let delivered = receiver.await.map_err(failed("receiver"))??;
    let challenge = pending["challenge"].as_str().unwrap_or_default().to_owned();
    ensure!(
        pending["state"] == "email_pending" && delivered.operation == challenge,
        "{pending}"
    );
    let confirm =
        json!({"challenge":challenge,"secret":delivered.code,"kind":"otp","confirm":true});
    let (status, _) = visitor
        .send(
            Method::POST,
            "/api/control/v1/auth/email/confirm",
            Some(confirm.clone()),
        )
        .await?;
    ensure!(status != 200, "signed in before the delivery statement");
    #[derive(serde::Serialize)]
    struct Statement<'a> {
        version: u32,
        delivery_id: String,
        installation: &'a str,
        operation_id: &'a str,
        message_commitment: &'a str,
        provider_id: &'a str,
        delivered_at: i64,
        expires_at: i64,
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(failed("clock"))?
        .as_secs() as i64;
    let mut id = [0; 32];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut id)
        .map_err(|_| "random".to_owned())?;
    let statement = Statement {
        version: 1,
        delivery_id: hex(&id),
        installation,
        operation_id: &challenge,
        message_commitment: &delivered.commitment,
        provider_id: MAIL_PROVIDER,
        delivered_at: now,
        expires_at: now + 300,
    };
    let statement = serde_json::to_vec(&statement).map_err(failed("statement"))?;
    let sign = |key: &ring::signature::Ed25519KeyPair| {
        let mut message = b"rolvya/independent-mail-delivery/v1\0".to_vec();
        message.extend(&statement);
        serde_json::to_vec(&json!({
            "statement":serde_json::from_slice::<Value>(&statement).unwrap_or(Value::Null),
            "signature":STANDARD.encode(key.sign(&message).as_ref()),
        }))
        .map_err(failed("proof"))
    };
    let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
        .map_err(failed("signer"))?;
    let other =
        ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(failed("signer"))?;
    ensure!(
        host(b, &["offline-record-mail-delivery", c], &sign(&other)?).is_err(),
        "delivery signed by another key recorded"
    );
    host(
        b,
        &["offline-record-mail-delivery", c],
        &sign(&i.mail.signer)?,
    )?;
    visitor
        .post("/api/control/v1/auth/email/confirm", confirm.clone())
        .await?;
    visitor.csrf = csrf(&visitor.get("/api/control/v1/auth/session").await?);
    visitor.get(&format!("{BASE}/activity-archive")).await?;
    let (status, _) = i
        .browser()
        .await?
        .send(
            Method::POST,
            "/api/control/v1/auth/email/confirm",
            Some(confirm),
        )
        .await?;
    ensure!(status != 200, "one-use code redeemed twice");
    Ok(())
}
impl Mail {
    /// Binds the receiver before the request, so that the one dispatch finds it.
    async fn expect(&self) -> Outcome<tokio::task::JoinHandle<Outcome<Delivered>>> {
        let listener = tokio::net::TcpListener::bind(self.listen)
            .await
            .map_err(failed("smtp listener"))?;
        let server = rustls::ServerConfig::builder_with_provider(tls_provider().into())
            .with_safe_default_protocol_versions()
            .map_err(failed("smtp tls"))?
            .with_no_client_auth()
            .with_single_cert(
                vec![self.certificate.clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(self.key.clone()).into(),
            )
            .map_err(failed("smtp tls"))?;
        let acceptor = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(server));
        Ok(tokio::spawn(async move {
            tokio::time::timeout(Duration::from_secs(30), receive(listener, acceptor))
                .await
                .map_err(failed("smtp timeout"))?
        }))
    }
}
/// One implicit-TLS SMTP session that accepts one message for the fixture account.
async fn receive(
    listener: tokio::net::TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
) -> Outcome<Delivered> {
    let (socket, _) = listener.accept().await.map_err(failed("smtp accept"))?;
    let tls = acceptor
        .accept(socket)
        .await
        .map_err(failed("smtp handshake"))?;
    let mut stream = tokio::io::BufReader::new(tls);
    let mut total = 0;
    say(&mut stream, b"220 offline receiver\r\n").await?;
    for (prefix, response) in [
        ("EHLO ", "250 offline\r\n"),
        ("AUTH PLAIN ", "235 authenticated\r\n"),
        ("MAIL FROM:<control@example.test>", "250 ok\r\n"),
        ("RCPT TO:<owner@example.test>", "250 ok\r\n"),
        ("DATA", "354 send\r\n"),
    ] {
        let line = read(&mut stream, &mut total).await?;
        ensure!(line.starts_with(prefix), "smtp: {prefix}");
        if let Some(auth) = line
            .strip_prefix(prefix)
            .filter(|_| prefix == "AUTH PLAIN ")
        {
            let auth = STANDARD
                .decode(auth.trim_end())
                .map_err(failed("smtp auth"))?;
            ensure!(
                auth == [b"\0offline-sender\0".as_slice(), SMTP_SECRET.as_bytes()].concat(),
                "smtp credential"
            );
        }
        say(&mut stream, response.as_bytes()).await?;
    }
    let (mut operation, mut commitment, mut code) = (None, None, None);
    let mut purpose = false;
    loop {
        let line = read(&mut stream, &mut total).await?;
        if line == ".\r\n" {
            break;
        }
        let value = line.trim_end().to_owned();
        if purpose {
            code = Some(value.clone());
        }
        purpose = value == "Purpose: login";
        if let Some(v) = value.strip_prefix("X-Rolvya-Operation: ") {
            operation = Some(v.to_owned());
        }
        if let Some(v) = value.strip_prefix("X-Rolvya-Commitment: ") {
            commitment = Some(v.to_owned());
        }
    }
    say(&mut stream, b"250 accepted\r\n").await?;
    Ok(Delivered {
        operation: operation.ok_or("no operation header")?,
        commitment: commitment.ok_or("no commitment header")?,
        code: code.ok_or("no code")?,
    })
}
type Smtp = tokio::io::BufReader<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>;
async fn say(s: &mut Smtp, line: &[u8]) -> Outcome<()> {
    use tokio::io::AsyncWriteExt;
    s.get_mut()
        .write_all(line)
        .await
        .map_err(failed("smtp write"))?;
    s.get_mut().flush().await.map_err(failed("smtp write"))
}
/// One line, with the whole session capped.
async fn read(s: &mut Smtp, total: &mut usize) -> Outcome<String> {
    use tokio::io::AsyncBufReadExt;
    let mut line = String::new();
    s.read_line(&mut line).await.map_err(failed("smtp read"))?;
    *total += line.len();
    ensure!(!line.is_empty() && *total < 16384, "smtp input");
    Ok(line)
}
/// Orderly stop; the log must name the offline profile.
fn stop(service: &mut Service) -> Outcome<()> {
    let target = rustix::process::Pid::from_raw(service.0.id() as i32).ok_or("process")?;
    rustix::process::kill_process(target, rustix::process::Signal::TERM).map_err(failed("stop"))?;
    let mut log = String::new();
    service
        .0
        .stdout
        .take()
        .ok_or("service output")?
        .read_to_string(&mut log)
        .map_err(failed("service output"))?;
    let status = service.0.wait().map_err(failed("service exit"))?;
    ensure!(status.success(), "{log}");
    ensure!(log.contains("\"offline_validation_profile\""), "{log}");
    Ok(())
}
