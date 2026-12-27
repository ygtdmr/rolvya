//! PROD-04 live evidence. One scenario runs against the simulated remote in CI and,
//! started by hand, against the Owner's sandbox repository. The accepted result is
//! synthetic in both cases, so this is never evidence about an installed controller.
use super::fixture::*;
use super::*;
use crate::controller_keys::secret_broker::github_consumer as consumer;
use reqwest::Method;

/// Names the private folder: `sandbox.json`, `private-key.pem` and `webhook-secret`.
const FOLDER: &str = "ROLVYA_GITHUB_SANDBOX";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Sandbox {
    app_id: i64,
    installation_id: i64,
    repository_id: i64,
    location: String,
}
async fn sandbox(mode: GitHubMode) -> Fixture {
    let folder = std::path::PathBuf::from(std::env::var_os(FOLDER).expect(FOLDER));
    let read = |name: &str| std::fs::read(folder.join(name)).unwrap();
    let s: Sandbox = serde_json::from_slice(&read("sandbox.json")).unwrap();
    let pkcs8 = consumer::pkcs8_from_pem(&read("private-key.pem")).unwrap();
    Fixture::new_live(Live {
        signing: consumer::signing_record(s.app_id, &pkcs8)
            .unwrap()
            .as_bytes()
            .to_vec(),
        webhook: read("webhook-secret").trim_ascii().to_vec(),
        access: GitHubAccess {
            app_id: s.app_id,
            installation_id: s.installation_id,
            repository_id: s.repository_id,
            mode,
        },
        location: s.location,
    })
    .await
}
/// One line for each distinct call, without repository, branch or object names.
fn matrix(f: &Fixture) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for c in &f.remote.http.trace.lock().unwrap().calls {
        let path = c.path.split('?').next().unwrap();
        let path = path
            .replace(&f.binding.location, "{repository}")
            .split('/')
            .map(|part| {
                let object = part.len() >= 40 && part.bytes().all(|b| b.is_ascii_hexdigit());
                let number = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
                if object || number { "{id}" } else { part }
            })
            .collect::<Vec<_>>()
            .join("/");
        let line = format!(
            "{} {} {path} {} needs {} {}",
            c.credential,
            c.method,
            c.status,
            c.accepted.as_deref().unwrap_or("-"),
            c.message.as_deref().unwrap_or("")
        );
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines
}
/// Runs `scenario`, then revokes every token it received, also after a failure.
async fn with_revocation<F>(f: Fixture, scenario: fn(Arc<tokio::sync::Mutex<Fixture>>) -> F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let f = Arc::new(tokio::sync::Mutex::new(f));
    let result = tokio::spawn(scenario(f.clone())).await;
    let f = f.lock().await;
    let usable = f.remote.http.revoke_tokens().await;
    for line in matrix(&f) {
        println!("call: {line}");
    }
    result.unwrap();
    assert_eq!(usable, 0, "tokens left usable");
}
async fn inspection(f: Arc<tokio::sync::Mutex<Fixture>>) {
    let mut f = f.lock().await;
    let mode = GitHubMode::ReadOnly;
    f.remote.access = Some(access(&f, mode));
    let report = f.remote.inspect(&f.project).await.unwrap();
    assert_eq!(report.location, f.binding.location);
}
async fn suspended(f: Arc<tokio::sync::Mutex<Fixture>>) {
    let f = f.lock().await;
    assert_eq!(
        f.remote.inspect(&f.project).await.unwrap_err(),
        GitError::Revoked
    );
}
async fn publication(f: Arc<tokio::sync::Mutex<Fixture>>) {
    let mut f = f.lock().await;
    let main = "refs/heads/main";
    f.remote.access = Some(access(&f, GitHubMode::ReadOnly));
    let base = f.remote.inspect(&f.project).await.unwrap().head;
    let lease = f.lease("task-a").await;
    let prepared = f
        .remote
        .prepare(&f.co, &lease, &base, "results/task-a.json")
        .await
        .unwrap();
    // The host gate refuses the write while it is read-only.
    assert_eq!(
        f.remote
            .publish(&f.co, &f.project, &prepared.operation)
            .await
            .unwrap_err(),
        GitError::Denied
    );
    f.remote.access = Some(access(&f, GitHubMode::Publish));
    for _ in 0..2 {
        let receipt = f
            .remote
            .publish(&f.co, &f.project, &prepared.operation)
            .await
            .unwrap();
        assert_eq!(receipt.state, PublicationState::Published);
        assert_eq!(receipt.commit, prepared.commit);
    }
    let mut number = 0;
    for _ in 0..2 {
        let n = f
            .remote
            .create_pull_request(&f.co, &f.project, &prepared.operation)
            .await
            .unwrap();
        assert!(number == 0 || number == n, "a second pull request appeared");
        number = n;
    }
    println!("published one isolated branch and draft pull request {number}");
    let mut tx = f.store.pool.begin().await.unwrap();
    let now = f.remote.now().unwrap();
    let consent = consent::current(&mut tx, &f.remote.key, &f.project, now)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let token = f.remote.token(&consent, "pull_request").await.unwrap();
    let list = format!("/repos/{}/pulls?state=all", token.location);
    let pulls = f.remote.http.get(&token, &list).await.unwrap();
    let pull = pulls
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["number"] == number)
        .unwrap();
    assert_eq!(pull["draft"], true);
    assert!(pull["merged_at"].is_null());

    // The branch rule, not a missing permission, must stop a write to `main`: the
    // token may write contents and the update is a fast-forward.
    let token = f.remote.token(&consent, "publication").await.unwrap();
    let (status, reply) = f
        .remote
        .http
        .probe(
            &token,
            Method::PATCH,
            &format!("/repos/{}/git/{main}", token.location),
            Some(json!({"sha":prepared.commit,"force":false})),
        )
        .await;
    println!("write to main: {status} {}", reply["message"]);
    let http = &f.remote.http;
    assert_eq!(http.reference(&token, main).await.unwrap(), Some(base));
    assert_eq!(
        http.reference(&token, &prepared.reference).await.unwrap(),
        Some(prepared.commit.clone())
    );

    // A revoked token stops working at once.
    let (revoked, _) = http
        .probe(&token, Method::DELETE, "/installation/token", None)
        .await;
    assert_eq!(revoked, 204);
    assert_eq!(
        http.reference(&token, main).await.unwrap_err(),
        GitError::Denied
    );
    assert!((400..500).contains(&status), "main accepted a direct write");
    assert!(
        reply["message"].as_str().unwrap().contains("rule"),
        "refused for another reason"
    );
}
#[tokio::test]
async fn simulated_evidence_run() {
    with_revocation(Fixture::new().await, publication).await;
}
#[tokio::test]
#[ignore = "contacts GitHub: reads the Owner's sandbox"]
async fn live_sandbox_inspection() {
    with_revocation(sandbox(GitHubMode::ReadOnly).await, inspection).await;
}
#[tokio::test]
#[ignore = "contacts GitHub: writes a branch and a draft pull request to the Owner's sandbox"]
async fn live_sandbox_publication() {
    with_revocation(sandbox(GitHubMode::Publish).await, publication).await;
}
/// Run only while the Owner has suspended the installation in GitHub's settings.
#[tokio::test]
#[ignore = "contacts GitHub: expects a suspended installation"]
async fn live_sandbox_suspension() {
    with_revocation(sandbox(GitHubMode::ReadOnly).await, suspended).await;
}
