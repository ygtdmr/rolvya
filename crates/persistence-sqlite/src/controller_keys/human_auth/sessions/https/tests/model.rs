use super::*;
use crate::controller_keys::secret_broker::{self as broker, model_intake};
use crate::controller_keys::worker_auth::https::agent::fixture::models_provider;
use reqwest::Method;
use serde_json::{Value, json};

const KEY: &str = "sk-ant-synthetic-key-0123456789abcdefghijklmnop";
const MODEL: &str = "claude-haiku-5-5";

/// ADR 0059 over the real TLS adapter, from the stored key to the cancelled permit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn browser_owner_connects_checks_permits_and_cancels_paid_model_calls() {
    let seed = browser_seed(false).await;
    let access = ModelAccess {
        provider: "anthropic".into(),
        account: "main".into(),
        models: vec![MODEL.into()],
    };
    let bootstrap = crate::controller_keys::ControllerBootstrap::open(
        seed.store.clone(),
        &seed.root.path().join("keys"),
        crate::controller_keys::ServiceIdentity::current(),
        &[],
    )
    .await
    .unwrap();
    let (endpoint, provider, count) =
        models_provider(KEY, &[(MODEL, 200, json!({"type":"model","id":MODEL}))]).await;
    let registry = ProviderRegistry::fixture_live(&bootstrap, &access, &endpoint).await;
    let r = Running::start_with(seed, None, None, None, Some((access, registry))).await;
    let base = format!("/api/control/v1/projects/{}", r.seed.project.as_str());
    let path = |rest: &str| format!("{base}/model-access{rest}");

    let mut viewer = Browser::new(&r);
    assert_eq!(viewer.login(&r, true).await.0, 200);
    assert_eq!(viewer.call(Method::GET, &path(""), None, None).await.0, 403);
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let csrf = b.session().await.1["csrf"].as_str().unwrap().to_owned();
    let password = std::str::from_utf8(&r.seed.credential.0).unwrap();
    assert_eq!(
        b.call(Method::GET, &path(""), None, None).await.1["setup"]["step"],
        "key"
    );
    let confirm = json!({"confirm":true});
    let mut post = async |rest: &str, body: Value| {
        b.call(
            Method::POST,
            &format!("{base}/{rest}"),
            Some(body),
            Some(&csrf),
        )
        .await
    };
    assert_eq!(
        post("model-access/prepare", confirm.clone()).await.0,
        409,
        "nothing to approve without a key"
    );
    let mut tx = r.seed.store.pool.begin().await.unwrap();
    broker::fixture_record(
        &mut tx,
        &bootstrap.load_existing().await.unwrap(),
        &model_intake::scope(&r.seed.project, "anthropic", "main").unwrap(),
        &broker::SecretValue::new(KEY.as_bytes().to_vec()).unwrap(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    assert_eq!(
        post("model-access/prepare", json!({"confirm":false}))
            .await
            .0,
        400
    );
    let (status, staged) = post("model-access/prepare", confirm.clone()).await;
    assert_eq!(status, 200, "{staged}");
    let proposal = json!({"proposal":staged["proposal"],"digest":staged["digest"],"confirm":true});
    let mut decide = async |rest: &str, proposal: &Value| {
        let (status, v) = post(rest, json!({"stage":"prepare","proposal":proposal})).await;
        assert_eq!(status, 200, "{v}");
        let action = v["action"].clone();
        let run = json!({"stage":"execute","proposal":proposal,"action":action});
        assert_ne!(post(rest, run.clone()).await.0, 200, "no password yet");
        let proof = json!({"stage":"password","proposal":proposal,"action":action,
            "password":password,"totp":null});
        assert_eq!(post(rest, proof).await.0, 200);
        let (status, v) = post(rest, run).await;
        assert_eq!((status, &v["state"]), (200, &json!("committed")), "{v}");
        action.as_str().unwrap().to_owned()
    };
    decide("connections/provider", &proposal).await;
    let (status, v) = post("model-access/check", confirm.clone()).await;
    assert_eq!((status, &v["state"]), (200, &json!("checked")), "{v}");
    assert_eq!(count.load(Ordering::SeqCst), 1);

    let (_, v) = b.call(Method::GET, &path(""), None, None).await;
    let setup = &v["setup"];
    assert_eq!(setup["step"], "permit");
    assert!(!v.to_string().contains(KEY));
    let permit = json!({"confirm":true,"terms":{
        "connection":setup["connection"]["id"],"credentialVersion":setup["credentialVersion"],
        "models":[MODEL],"prices":setup["prices"]["digest"],"amount":50,"days":1}});
    let mut post = async |rest: &str, body: Value| {
        b.call(
            Method::POST,
            &format!("{base}/{rest}"),
            Some(body),
            Some(&csrf),
        )
        .await
    };
    for (field, value) in [
        ("days", json!(8)),
        ("amount", json!(0)),
        ("extra", json!(1)),
    ] {
        let mut bad = permit.clone();
        bad["terms"][field] = value;
        let (status, _) = post(
            "model-access/permit",
            json!({"stage":"prepare","proposal":bad}),
        )
        .await;
        assert_eq!(status, 400, "{field}");
    }
    let (_, v) = post(
        "model-access/permit",
        json!({"stage":"prepare","proposal":permit}),
    )
    .await;
    let action = v["action"].clone();
    let proof = |password: &str| json!({"stage":"password","proposal":permit,"action":action,"password":password,"totp":null});
    let run = json!({"stage":"execute","proposal":permit,"action":action});
    assert_eq!(
        post("model-access/permit", proof("incorrect-password"))
            .await
            .0,
        422
    );
    assert_ne!(post("model-access/permit", run.clone()).await.0, 200);
    assert_eq!(post("model-access/permit", proof(password)).await.0, 200);
    assert_eq!(post("model-access/permit", run).await.0, 200);
    let id = action.as_str().unwrap().to_owned();
    let (status, receipt) = b
        .call(Method::GET, &path(&format!("/permit/{id}")), None, None)
        .await;
    assert_eq!((status, &receipt["state"]), (200, &json!("committed")));
    let (_, v) = b.call(Method::GET, &path(""), None, None).await;
    assert_eq!(v["setup"]["permit"]["status"], "active");
    let cancel = json!({"permit":id,"confirm":true});
    let cancel_path = path("/cancel");
    assert_ne!(
        b.call(Method::POST, &cancel_path, Some(cancel.clone()), None)
            .await
            .0,
        200,
        "needs the request token of the session"
    );
    for expected in [200, 409] {
        let (status, _) = b
            .call(
                Method::POST,
                &cancel_path,
                Some(cancel.clone()),
                Some(&csrf),
            )
            .await;
        assert_eq!(status, expected);
    }
    let (_, v) = b.call(Method::GET, &path(""), None, None).await;
    assert_eq!(v["setup"]["permit"]["status"], "cancelled");
    provider.abort();
    r.close().await;
}
/// Without an account in the host configuration the panel has nothing to offer.
#[tokio::test]
async fn browser_reads_no_model_account_when_the_host_names_none() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let path = "/api/control/v1/projects/project-a/model-access";
    let (status, v) = b.call(Method::GET, path, None, None).await;
    assert_eq!((status, &v["setup"]), (200, &Value::Null));
    let csrf = b.session().await.1["csrf"].as_str().unwrap().to_owned();
    let check = format!("{path}/check");
    let (status, _) = b
        .call(
            Method::POST,
            &check,
            Some(json!({"confirm":true})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 503);
    r.close().await;
}
