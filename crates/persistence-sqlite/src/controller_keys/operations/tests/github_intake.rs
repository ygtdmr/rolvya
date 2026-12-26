use super::*;
use crate::controller_keys::secret_broker::{
    RecordId, RecordScope, SecretPurpose, github_consumer, github_intake as intake,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};

const APP: i64 = 6404;
const SECRET: &[u8] = b"synthetic-webhook-secret-0123456789abcdef";

fn openssl(args: &[&str], input: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut child = std::process::Command::new("openssl")
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // A key generator may exit without reading its empty input.
    let _ = child.stdin.take().unwrap().write_all(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    output.stdout
}
/// PKCS#1 PEM, the form GitHub issues.
fn pem(bits: &str) -> Vec<u8> {
    openssl(&["genrsa", "-traditional", bits], b"")
}
fn pkcs8(pem: &[u8]) -> Vec<u8> {
    openssl(&["pkcs8", "-topk8", "-nocrypt", "-outform", "DER"], pem)
}
struct Intake {
    f: Fixture,
    project: crate::ProjectId,
    files: usize,
}
impl Intake {
    async fn new() -> Self {
        let f = Fixture::new().await;
        f.initialize().await;
        let project = crate::ProjectId::new("project-g").unwrap();
        f.op.store
            .create_project(&project, &crate::PrincipalId::new("legacy-owner").unwrap())
            .await
            .unwrap();
        Self {
            f,
            project,
            files: 0,
        }
    }
    fn file(&mut self, bytes: &[u8]) -> PathBuf {
        self.files += 1;
        let path = self.f.root.path().join(format!("config/in-{}", self.files));
        write_private(&path, bytes);
        path
    }
    fn request(&mut self, id: &str, key: &[u8], secret: &[u8]) -> GitHubAppIntake {
        GitHubAppIntake {
            project: self.project.as_str().into(),
            request: id.into(),
            app_id: APP,
            private_key_file: self.file(key),
            webhook_secret_file: self.file(secret),
            replace: None,
        }
    }
    async fn stored(&self, record: (&str, &str), version: u64) -> Vec<u8> {
        let key = self.f.op.bootstrap.load_existing().await.unwrap();
        let mut c = self.f.op.store.pool.acquire().await.unwrap();
        let scope = RecordScope {
            connection: intake::scope(&self.project, APP).unwrap(),
            record: RecordId::new(record.0).unwrap(),
            purpose: SecretPurpose::new(record.1).unwrap(),
        };
        intake::stored_fixture(&mut c, &key, &scope, version).await
    }
    async fn versions(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM secret_versions")
            .fetch_one(&self.f.op.store.pool)
            .await
            .unwrap()
    }
}
#[test]
fn github_pem_becomes_the_pkcs8_openssl_produces_and_other_keys_are_refused() {
    let key = pem("2048");
    let der = github_consumer::pkcs8_from_pem(&key).unwrap();
    assert_eq!(der.as_slice(), pkcs8(&key));
    let crlf = String::from_utf8(key.clone())
        .unwrap()
        .replace('\n', "\r\n");
    assert_eq!(
        github_consumer::pkcs8_from_pem(crlf.as_bytes()).unwrap(),
        der
    );
    let text = String::from_utf8(key.clone()).unwrap();
    for refused in [
        String::new(),
        "not a key".into(),
        format!("note\n{text}"),
        format!("{text}{text}"),
        String::from_utf8(openssl(&["pkcs8", "-topk8", "-nocrypt"], &key)).unwrap(),
        String::from_utf8(openssl(
            &[
                "rsa",
                "-traditional",
                "-aes128",
                "-passout",
                "pass:synthetic",
            ],
            &key,
        ))
        .unwrap(),
    ] {
        assert!(github_consumer::pkcs8_from_pem(refused.as_bytes()).is_err());
    }
    // Well-formed PEM is not enough: the signer must accept the key.
    let garbage = format!(
        "-----BEGIN RSA PRIVATE KEY-----\n{}\n-----END RSA PRIVATE KEY-----\n",
        STANDARD.encode([7; 600])
    );
    let garbage = github_consumer::pkcs8_from_pem(garbage.as_bytes()).unwrap();
    assert!(github_consumer::signing_record(APP, &garbage).is_err());
    let small = github_consumer::pkcs8_from_pem(&pem("1024")).unwrap();
    assert!(github_consumer::signing_record(APP, &small).is_err());
}
#[tokio::test]
async fn github_intake_encrypts_replays_and_replaces_exact_versions() {
    let mut t = Intake::new().await;
    let (first, second) = (pem("2048"), pem("2048"));
    let r = t.request("intake-1", &first, SECRET);
    let references = t.f.op.github_app_intake(&r).await.unwrap();
    for (reference, record) in [
        (&references.signing_key, intake::SIGNING),
        (&references.webhook_secret, intake::WEBHOOK),
    ] {
        assert_eq!(reference.connection, "github-app");
        assert_eq!(reference.account, "app-6404");
        assert_eq!(reference.record, record.0);
        assert_eq!(reference.version, 1);
    }
    let body = |key: &[u8]| serde_json::json!({"format":1,"app_id":APP,"pkcs8":STANDARD.encode(pkcs8(key))});
    let signing: serde_json::Value =
        serde_json::from_slice(&t.stored(intake::SIGNING, 1).await).unwrap();
    assert_eq!(signing, body(&first));
    assert_eq!(t.stored(intake::WEBHOOK, 1).await, SECRET);
    // The same request is a replay; the same request with another key is not.
    assert_eq!(t.f.op.github_app_intake(&r).await.unwrap(), references);
    let changed = t.request("intake-1", &second, SECRET);
    assert!(t.f.op.github_app_intake(&changed).await.is_err());
    // A new request cannot silently overwrite, and a stale version cannot replace.
    let again = t.request("intake-2", &second, SECRET);
    assert!(t.f.op.github_app_intake(&again).await.is_err());
    let mut replace = t.request("intake-3", &second, &[b'w'; 40]);
    replace.replace = Some(StoredVersions {
        signing_key: 2,
        webhook_secret: 2,
    });
    assert!(t.f.op.github_app_intake(&replace).await.is_err());
    assert_eq!(t.versions().await, 2);
    replace.request = "intake-4".into();
    replace.replace = Some(StoredVersions {
        signing_key: 1,
        webhook_secret: 1,
    });
    let replaced = t.f.op.github_app_intake(&replace).await.unwrap();
    assert_eq!(replaced.signing_key.version, 2);
    assert_eq!(replaced.webhook_secret.version, 2);
    let signing: serde_json::Value =
        serde_json::from_slice(&t.stored(intake::SIGNING, 2).await).unwrap();
    assert_eq!(signing, body(&second));
    // Neither the database nor its log holds a secret in any stored form.
    let secrets = [
        SECRET.to_vec(),
        STANDARD.encode(pkcs8(&first)).into_bytes()[60..124].to_vec(),
        pkcs8(&first)[60..124].to_vec(),
    ];
    for suffix in ["", "-wal"] {
        let path = format!("{}{suffix}", t.f.config.database.display());
        let bytes = std::fs::read(path).unwrap();
        for s in &secrets {
            assert!(!bytes.windows(s.len()).any(|w| w == s));
        }
    }
}
#[tokio::test]
async fn github_intake_refuses_unsafe_input_before_any_write() {
    let mut t = Intake::new().await;
    let key = pem("2048");
    let mut refused = Vec::new();
    for secret in [
        &b"short"[..],
        b"synthetic-webhook-secret-0123456789abcdef\n",
        &[b'x'; 129],
    ] {
        refused.push(t.request("bad-secret", &key, secret));
    }
    refused.push(t.request("bad-key", b"not a key", SECRET));
    let mut r = t.request("bad-app", &key, SECRET);
    r.app_id = 0;
    refused.push(r);
    let mut r = t.request("bad-project", &key, SECRET);
    r.project = "unknown-project".into();
    refused.push(r);
    let r = t.request("readable", &key, SECRET);
    std::fs::set_permissions(&r.private_key_file, std::fs::Permissions::from_mode(0o644)).unwrap();
    refused.push(r);
    let mut r = t.request("symlink", &key, SECRET);
    let link = t.f.root.path().join("config/link");
    std::os::unix::fs::symlink(&r.private_key_file, &link).unwrap();
    r.private_key_file = link;
    refused.push(r);
    let mut r = t.request("inside", &key, SECRET);
    r.private_key_file = t.f.config.scratch.join("key.pem");
    write_private(&r.private_key_file, &key);
    refused.push(r);
    let mut r = t.request("relative", &key, SECRET);
    r.private_key_file = "key.pem".into();
    refused.push(r);
    for r in &refused {
        assert!(t.f.op.github_app_intake(r).await.is_err(), "{}", r.request);
    }
    let connections: i64 = sqlx::query_scalar("SELECT count(*) FROM secret_connections")
        .fetch_one(&t.f.op.store.pool)
        .await
        .unwrap();
    assert_eq!((connections, t.versions().await), (0, 0));
}
#[tokio::test]
async fn github_intake_is_refused_while_a_restore_hold_exists() {
    let mut t = Intake::new().await;
    let r = t.request("intake-held", &pem("2048"), SECRET);
    sqlx::query("INSERT INTO controller_restore_holds VALUES(?,?,?,?)")
        .bind(random_id().unwrap())
        .bind(random_id().unwrap())
        .bind(random_id().unwrap())
        .bind(now().unwrap())
        .execute(&t.f.op.store.pool)
        .await
        .unwrap();
    assert_eq!(
        t.f.op.github_app_intake(&r).await.err(),
        Some(OperationError::RecoveryRequired)
    );
    assert_eq!(t.versions().await, 0);
}
#[tokio::test]
async fn github_access_is_absent_by_default_and_its_configuration_is_strict() {
    let t = Intake::new().await;
    assert!(t.f.config.github.is_none());
    assert_eq!(
        t.f.op.github_inspect(&t.project).await.err(),
        Some(OperationError::InvalidConfiguration)
    );
    let base = serde_json::to_value(&t.f.config).unwrap();
    let parse = |github: serde_json::Value| {
        let mut v = base.clone();
        v["github"] = github;
        serde_json::from_value::<DeploymentConfig>(v)
            .map_err(|_| OperationError::InvalidConfiguration)
            .and_then(|c| c.validate().map(|()| c))
    };
    let valid = serde_json::json!({
        "app_id":APP,"installation_id":7,"repository_id":99,"mode":"read_only"
    });
    let config = parse(valid.clone()).unwrap();
    for (field, value) in [
        ("app_id", serde_json::json!(0)),
        ("installation_id", serde_json::json!(-1)),
        ("repository_id", serde_json::json!("99")),
        ("mode", serde_json::json!("merge")),
        ("origin", serde_json::json!("https://example.org")),
    ] {
        let mut v = valid.clone();
        v[field] = value;
        assert!(parse(v).is_err(), "{field}");
    }
    let mut v = valid;
    v.as_object_mut().unwrap().remove("mode");
    assert!(parse(v).is_err(), "the mode has no default");
    // Configured, but the Owner has consented to no binding: refused before any request.
    let Intake { f, project, .. } = t;
    f.op.close().await;
    let op = HostOperator::open(config).await.unwrap();
    assert_eq!(
        op.github_inspect(&project).await.err(),
        Some(OperationError::Unauthorized)
    );
}
