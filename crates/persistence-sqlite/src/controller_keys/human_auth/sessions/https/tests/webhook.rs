//! PROD-04: GitHub's deliveries over the real TLS listener.
use super::*;
use crate::controller_keys::github_app::{GitHubAccess, GitHubMode, GitHubRemote};

const PATH: &str = "/hooks/github";

/// What `serve` installs for a host configuration with these identities.
pub(super) fn configured(
    store: &crate::PlanStore,
    key: &crate::controller_keys::ControllerKey,
) -> GitHubRemote {
    let access = GitHubAccess {
        app_id: 123,
        installation_id: 7,
        repository_id: 99,
        mode: GitHubMode::ReadOnly,
    };
    GitHubRemote::receiver_fixture(store.clone(), key, &access)
}
/// The two records that the host command `github-app-intake` leaves. Returns the webhook
/// secret, which is new for every run.
pub(super) async fn store_keys(
    store: &crate::PlanStore,
    key: &crate::controller_keys::ControllerKey,
    project: &rolvya_domain::ids::ProjectId,
) -> String {
    let secret = [(); 2]
        .map(|()| crate::controller_keys::operations::random_id().unwrap())
        .concat();
    use crate::controller_keys::secret_broker::{self as broker, github_intake};
    for (name, value) in [
        (
            github_intake::SIGNING,
            b"synthetic-signing-never-used".as_slice(),
        ),
        (github_intake::WEBHOOK, secret.as_bytes()),
    ] {
        let scope = broker::RecordScope {
            connection: github_intake::scope(project, 123).unwrap(),
            record: broker::RecordId::new(name.0).unwrap(),
            purpose: broker::SecretPurpose::new(name.1).unwrap(),
        };
        let mut tx = store.pool.begin().await.unwrap();
        broker::fixture_record(
            &mut tx,
            key,
            &scope,
            &broker::SecretValue::new(value.to_vec()).unwrap(),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    secret
}

struct Delivery<'a> {
    id: &'a str,
    signature: String,
    body: Vec<u8>,
    extra: Vec<(&'static str, String)>,
}
async fn send(r: &Running, d: &Delivery<'_>) -> u16 {
    let mut request = r
        .http
        .post(format!("{}{PATH}", r.base))
        .header("content-type", "application/json")
        .header("x-github-event", "installation")
        .header("x-github-delivery", d.id)
        .header("x-hub-signature-256", &d.signature)
        .body(d.body.clone());
    for (name, value) in &d.extra {
        request = request.header(*name, value);
    }
    request.send().await.unwrap().status().as_u16()
}

#[tokio::test]
async fn signed_github_deliveries_restrict_the_binding_and_nothing_else_enters() {
    let (seed, git) = crate::controller_keys::github_app::operational_browser_seed(false).await;
    let access = GitHubAccess {
        app_id: 123,
        installation_id: 7,
        repository_id: 99,
        mode: GitHubMode::ReadOnly,
    };
    let receiver = GitHubRemote::open_receiver(&git.bootstrap, &access)
        .await
        .unwrap();
    let r = Running::start(seed, None, None, Some(receiver)).await;
    let delivery = |id, value: serde_json::Value| {
        let body = serde_json::to_vec(&value).unwrap();
        Delivery {
            id,
            signature: git.webhook_signature(&body),
            body,
            extra: Vec::new(),
        }
    };
    let suspend = || {
        delivery(
            "d-suspend",
            serde_json::json!({"action":"suspend","installation":{"id":7}}),
        )
    };
    let mut forged = suspend();
    forged.signature = format!("sha256={}", "0".repeat(64));
    assert_eq!(send(&r, &forged).await, 401);
    // Anything only a browser would add is refused, even with a valid signature.
    for extra in [
        ("origin", r.base.clone()),
        ("cookie", "__Host-rolvya=synthetic".into()),
        ("sec-fetch-site", "same-origin".into()),
        ("authorization", "Bearer synthetic".into()),
        ("x-forwarded-for", "203.0.113.7".into()),
    ] {
        let mut mixed = suspend();
        mixed.extra.push(extra);
        assert_eq!(send(&r, &mixed).await, 401);
    }
    let mut large = suspend();
    large.body = vec![b' '; 262_145];
    large.signature = git.webhook_signature(&large.body);
    assert_eq!(send(&r, &large).await, 400);
    let form = r
        .http
        .post(format!("{}{PATH}", r.base))
        .header("content-type", "application/x-www-form-urlencoded")
        .body("payload=%7B%7D")
        .send()
        .await
        .unwrap();
    assert_eq!(form.status(), 400);
    let read = r
        .http
        .get(format!("{}{PATH}", r.base))
        .send()
        .await
        .unwrap();
    assert_eq!(read.status(), 400);
    assert_eq!(git.count("git_webhook_deliveries").await, 0);

    let mut owner = Browser::new(&r);
    assert_eq!(owner.login(&r, false).await.0, 200);
    let path = format!(
        "/api/control/v1/projects/{}/snapshot",
        r.seed.project.as_str()
    );
    let github = |v: &serde_json::Value| {
        v["connections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["provider"] == "github")
            .unwrap()["status"]
            .clone()
    };
    let (_, before) = owner.call(reqwest::Method::GET, &path, None, None).await;
    assert_ne!(github(&before), "revoked");
    // GitHub's redelivery of the same message has no second effect.
    assert_eq!(send(&r, &suspend()).await, 202);
    assert_eq!(send(&r, &suspend()).await, 202);
    assert_eq!(git.count("git_webhook_deliveries").await, 1);
    let (_, after) = owner.call(reqwest::Method::GET, &path, None, None).await;
    assert_eq!(github(&after), "revoked");
    // The live view learns about it, so an open panel reads the new state.
    assert!(after["cursor"].as_i64() > before["cursor"].as_i64());
    r.close().await;
}

#[tokio::test]
async fn without_a_github_configuration_the_route_does_not_exist() {
    let (seed, git) = crate::controller_keys::github_app::operational_browser_seed(false).await;
    let r = Running::from_seed(seed, None).await;
    let body = br#"{"action":"suspend","installation":{"id":7}}"#.to_vec();
    let signed = Delivery {
        id: "d-1",
        signature: git.webhook_signature(&body),
        body,
        extra: Vec::new(),
    };
    assert_eq!(send(&r, &signed).await, 400);
    assert_eq!(git.count("git_webhook_deliveries").await, 0);
    r.close().await;
}

/// The panel's whole path on an installed controller: stored keys, setup, consent, delivery.
#[tokio::test]
async fn an_owner_consents_to_exactly_the_configured_repository() {
    use reqwest::Method;
    let seed = browser_seed(false).await;
    let (store, project) = (seed.store.clone(), seed.project.clone());
    let receiver = configured(&store, &seed.auth.key);
    let r = Running::start(seed, None, None, Some(receiver)).await;
    let path = format!(
        "/api/control/v1/projects/{}/connections/github/repository",
        project.as_str()
    );
    let mut viewer = Browser::new(&r);
    assert_eq!(viewer.login(&r, true).await.0, 200);
    assert_eq!(viewer.call(Method::GET, &path, None, None).await.0, 403);
    let mut owner = Browser::new(&r);
    assert_eq!(owner.login(&r, false).await.0, 200);
    let (status, v) = owner.call(Method::GET, &path, None, None).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["setup"]["repository"], 99);
    assert_eq!(v["setup"]["keys"], serde_json::Value::Null);
    assert_eq!(v["setup"]["consent"], serde_json::Value::Null);

    let secret = store_keys(&store, &r.server.auth.key, &project).await;
    let (_, v) = owner.call(Method::GET, &path, None, None).await;
    let setup = &v["setup"];
    assert_eq!(setup["keys"]["signing_key"]["version"], 1);
    assert!(!v.to_string().contains(&secret));
    // Exactly the draft that the panel builds from this answer.
    let binding = serde_json::json!({
        "project":project.as_str(),"app":setup["app"],"installation":setup["installation"],
        "repository":setup["repository"],"location":"synthetic/repository","source_branch":"main",
        "permissions":{"contents":"write","metadata":"read","pull_requests":"write"},
        "namespace":"RolvyaAttemptsV1","allowed_prefixes":["src/"],
        "signing_key":setup["keys"]["signing_key"],"webhook_secret":setup["keys"]["webhook_secret"],
        "expected_version":setup["version"],"valid_until":setup["now"].as_i64().unwrap() + 3600,
        "enabled":true,
    });
    let (_, s) = owner.session().await;
    let csrf = s["csrf"].as_str().unwrap().to_owned();
    let (status, staged) = owner
        .call(
            Method::POST,
            &format!("{path}/prepare"),
            Some(serde_json::json!({"binding":binding,"confirm":true})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200, "{staged}");
    let proposal =
        serde_json::json!({"proposal":staged["proposal"],"digest":staged["digest"],"confirm":true});
    let mut command = serde_json::json!({"stage":"prepare","proposal":proposal});
    let (_, prepared) = owner
        .call(Method::POST, &path, Some(command.clone()), Some(&csrf))
        .await;
    command["action"] = prepared["action"].clone();
    command["stage"] = "password".into();
    command["password"] = std::str::from_utf8(&r.seed.credential.0).unwrap().into();
    command["totp"] = serde_json::Value::Null;
    let (status, _) = owner
        .call(Method::POST, &path, Some(command), Some(&csrf))
        .await;
    assert_eq!(status, 200);
    let execute =
        serde_json::json!({"stage":"execute","proposal":proposal,"action":prepared["action"]});
    let (status, done) = owner
        .call(Method::POST, &path, Some(execute), Some(&csrf))
        .await;
    assert_eq!(
        (status, done["state"].as_str()),
        (200, Some("committed")),
        "{done}"
    );
    let consent = async |owner: &mut Browser| {
        owner.call(Method::GET, &path, None, None).await.1["setup"]["consent"].clone()
    };
    let recorded = consent(&mut owner).await;
    assert_eq!(recorded["status"], "registered");
    assert_eq!(recorded["matches"], true);

    let body = br#"{"action":"suspend","installation":{"id":7}}"#.to_vec();
    let mut mac =
        <hmac::Hmac<sha2::Sha256> as hmac::KeyInit>::new_from_slice(secret.as_bytes()).unwrap();
    hmac::Mac::update(&mut mac, &body);
    let signed = Delivery {
        id: "d-1",
        signature: format!("sha256={}", hex(&hmac::Mac::finalize(mac).into_bytes())),
        body,
        extra: Vec::new(),
    };
    assert_eq!(send(&r, &signed).await, 202);
    assert_eq!(consent(&mut owner).await["status"], "revoked");
    r.close().await;
}
