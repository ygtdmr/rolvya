use super::super::activity::ArchiveRead;
use super::*;
use crate::controller_keys::{
    provider_accounts::{
        ModelAccess, ProviderRegistry,
        permit::{self, Terms},
    },
    secret_broker::{self as broker, model_intake},
    worker_auth::https::agent::fixture::models_provider,
};
use crate::orchestration::coding::price;
use serde_json::{Value, json};

const KEY: &str = "sk-ant-synthetic-key-0123456789abcdefghijklmnop";
const HAIKU: &str = "claude-haiku-5-5";
const SONNET: &str = "claude-sonnet-5-6";

fn access() -> ModelAccess {
    ModelAccess {
        provider: "anthropic".into(),
        account: "main".into(),
        models: vec![HAIKU.into(), SONNET.into()],
    }
}
async fn bootstrap(f: &Fixture) -> crate::controller_keys::ControllerBootstrap {
    crate::controller_keys::ControllerBootstrap::open(
        f.s.a.store.clone(),
        &f.s.a.keys,
        crate::controller_keys::ServiceIdentity::current(),
        &[],
    )
    .await
    .unwrap()
}
/// As the host command stores it; calling it again adds a version.
async fn store_key(f: &Fixture) {
    let scope = model_intake::scope(&f.project, "anthropic", "main").unwrap();
    let b = broker::SecretBroker::open_model_intake(&bootstrap(f).await, scope.connection.clone())
        .await
        .unwrap();
    let admin = || broker::AdminRequest {
        actor: crate::PrincipalId::new(broker::github_intake::HOST_OPERATOR).unwrap(),
        request_id: request(),
    };
    let current = setup(f).await["credentialVersion"].as_u64();
    if current.is_none() {
        b.create_connection(&scope.connection, &admin())
            .await
            .unwrap();
    }
    b.put_secret(
        &broker::PutSecret {
            scope,
            expected: current.map(|v| broker::SecretVersion::new(v).unwrap()),
            administration: admin(),
        },
        broker::SecretValue::new(KEY.as_bytes().to_vec()).unwrap(),
    )
    .await
    .unwrap();
}
async fn setup(f: &Fixture) -> Value {
    let c = f.ctx(&f.owner, Operation::Read, 1);
    let read =
        f.s.a
            .auth
            .model_setup(&f.owner.handle, &f.project, Some(&access()), &c)
            .await
            .unwrap();
    match read {
        ArchiveRead::Found(v) => v["setup"].clone(),
        _ => panic!("the Owner reads the account"),
    }
}
/// Consents to the change that the controller proposes.
async fn connect(f: &Fixture) {
    let action =
        f.s.a
            .auth
            .prepare_model_connection(
                &f.owner.handle,
                &f.project,
                &access(),
                &f.ctx(&f.owner, Operation::Write, 1),
            )
            .await
            .unwrap();
    let id = f.prepare(&action).await;
    assert!(f.execute(&id, &action).await.is_err(), "needs the password");
    f.prove(&id).await;
    f.execute(&id, &action).await.unwrap();
}
fn known(model: &str) -> (&str, u16, Value) {
    (model, 200, json!({"type":"model","id":model}))
}
async fn check(
    f: &Fixture,
    key: &str,
    models: &[(&str, u16, Value)],
) -> (Result<(), AuthError>, usize) {
    let (endpoint, server, count) = models_provider(key, models).await;
    let registry = ProviderRegistry::fixture_live(&bootstrap(f).await, &access(), &endpoint).await;
    let result =
        f.s.a
            .auth
            .check_model_account(
                &f.owner.handle,
                &f.project,
                &access(),
                &registry,
                &f.ctx(&f.owner, Operation::Write, 1),
            )
            .await;
    server.abort();
    (result, count.load(std::sync::atomic::Ordering::SeqCst))
}
async fn ready() -> Fixture {
    let f = Fixture::new().await;
    store_key(&f).await;
    connect(&f).await;
    let (result, count) = check(&f, KEY, &[known(HAIKU), known(SONNET)]).await;
    result.unwrap();
    assert_eq!(count, 2, "one free request for each model");
    f
}
fn terms(setup: &Value) -> Terms {
    Terms {
        connection: setup["connection"]["id"].as_str().unwrap().into(),
        credential_version: setup["credentialVersion"].as_i64().unwrap(),
        models: vec![HAIKU.into()],
        prices: setup["prices"]["digest"].as_str().unwrap().into(),
        amount: 200,
        days: 7,
    }
}
async fn stage(f: &Fixture, terms: &Terms) -> Result<OwnerActionId, AuthError> {
    f.s.a
        .auth
        .prepare_owner_action(
            &f.owner.handle,
            &f.project,
            &OwnerAction::model_permit(terms.clone())?,
            &f.ctx(&f.owner, Operation::Write, 2),
        )
        .await
}
#[tokio::test]
async fn owner_connects_checks_and_permits_the_account_that_the_host_names() {
    let f = Fixture::new().await;
    let v = setup(&f).await;
    assert_eq!((&v["step"], &v["permit"]), (&json!("key"), &Value::Null));
    assert_eq!(v["prices"]["lines"].as_array().unwrap().len(), 3);
    store_key(&f).await;
    assert_eq!(setup(&f).await["step"], "connect");
    connect(&f).await;
    assert_eq!(setup(&f).await["step"], "check");
    assert!(
        stage(&f, &terms(&setup(&f).await)).await.is_err(),
        "an unchecked account gets no permit"
    );
    let uses = f.s.a.count("secret_events").await;
    check(&f, KEY, &[known(HAIKU), known(SONNET)])
        .await
        .0
        .unwrap();
    assert_eq!(f.s.a.count("secret_events").await, uses + 1, "recorded use");
    let v = setup(&f).await;
    assert_eq!(v["step"], "permit");

    let exact = terms(&v);
    let action = OwnerAction::model_permit(exact.clone()).unwrap();
    let id = f.prepare(&action).await;
    assert!(f.execute(&id, &action).await.is_err(), "needs the password");
    assert_eq!(f.s.a.count("model_permits").await, 0);
    f.prove(&id).await;
    let other = OwnerAction::model_permit(Terms {
        amount: 201,
        ..exact
    })
    .unwrap();
    assert!(f.execute(&id, &other).await.is_err(), "exact terms only");
    f.execute(&id, &action).await.unwrap();
    assert!(f.execute(&id, &action).await.is_err(), "consumed once");
    let permit = setup(&f).await["permit"].clone();
    let now = f.s.a.now();
    assert_eq!(
        permit,
        json!({"id":id.as_str(),"status":"active","models":[HAIKU],"amount":200,"used":0,
            "calls":0,"grantedAt":now,"expiresAt":now+7*86400,"credentialVersion":1})
    );
    // It starts nothing and raises no budget.
    assert_eq!(f.s.a.count("dispatch_outbox").await, 0);
    assert_eq!(f.s.a.count("budget_approvals").await, 0);
    for statement in [
        "UPDATE model_permits SET amount=1000",
        "DELETE FROM model_permits",
        "INSERT INTO model_permits SELECT permit_id||'x',project_id,actor,connection_id,amount,granted_at,expires_at,record,mac FROM model_permits",
    ] {
        assert!(
            sqlx::query(statement)
                .execute(&f.s.a.store.pool)
                .await
                .is_err(),
            "{statement}"
        );
    }
    let cancel = async |id: &str| {
        f.s.a
            .auth
            .cancel_model_permit(
                &f.owner.handle,
                &f.project,
                id,
                &f.ctx(&f.owner, Operation::Write, 1),
            )
            .await
    };
    assert!(cancel("other").await.is_err());
    cancel(id.as_str()).await.unwrap();
    assert!(cancel(id.as_str()).await.is_err());
    assert_eq!(setup(&f).await["permit"]["status"], "cancelled");
}
#[tokio::test]
async fn a_permit_is_refused_when_its_terms_do_not_describe_the_current_account() {
    let f = ready().await;
    let good = terms(&setup(&f).await);
    for change in 0..11 {
        let mut t = good.clone();
        match change {
            0 => t.amount = 0,
            1 => t.amount = permit::MAX_AMOUNT + 1,
            2 => t.days = 0,
            3 => t.days = 8,
            4 => t.models.clear(),
            5 => t.models = vec![HAIKU.into(), HAIKU.into()],
            6 => t.models = vec!["claude-unknown".into()],
            // Listed, but the Owner did not approve it for this account.
            7 => t.models = vec!["claude-opus-5-6".into()],
            8 => t.prices = "0".repeat(64),
            9 => t.credential_version = 2,
            _ => t.connection = "other-connection".into(),
        }
        assert!(stage(&f, &t).await.is_err(), "{change}");
    }
    // A prepared and proven permit does not survive a new key.
    let action = OwnerAction::model_permit(good.clone()).unwrap();
    let id = f.prepare(&action).await;
    f.prove(&id).await;
    store_key(&f).await;
    assert!(f.execute(&id, &action).await.is_err());
    assert_eq!(f.s.a.count("model_permits").await, 0);
    assert_eq!(setup(&f).await["step"], "connect");
    connect(&f).await;
    assert_eq!(setup(&f).await["step"], "check");
    check(&f, KEY, &[known(HAIKU), known(SONNET)])
        .await
        .0
        .unwrap();
    let t = terms(&setup(&f).await);
    assert_eq!(t.credential_version, 2);
    stage(&f, &t).await.unwrap();
    // The check holds for 30 days.
    f.s.a.advance(30 * 86400);
    let mut c = f.s.a.store.pool.acquire().await.unwrap();
    assert!(
        permit::validate(&mut c, &f.s.a.auth.key, &f.project, &t, f.s.a.now())
            .await
            .is_err()
    );
}
#[tokio::test]
async fn a_failed_check_changes_nothing_and_tells_a_refusal_from_an_outage() {
    let f = Fixture::new().await;
    store_key(&f).await;
    connect(&f).await;
    let busy = (SONNET, 529, json!({}));
    let other = (SONNET, 200, json!({"type":"model","id":"claude-sonnet"}));
    let large = (SONNET, 200, json!({"id":"x".repeat(70_000)}));
    for (key, second, expected) in [
        ("another-key", known(SONNET), AuthError::Denied),
        (KEY, ("claude-else", 200, json!({})), AuthError::Denied),
        (KEY, other, AuthError::Denied),
        (KEY, busy, AuthError::Unavailable),
        (KEY, large, AuthError::Unavailable),
    ] {
        let (result, _) = check(&f, key, &[known(HAIKU), second]).await;
        assert_eq!(result.unwrap_err(), expected);
        assert_eq!(setup(&f).await["step"], "check");
    }
    assert_eq!(f.s.a.count("provider_connection_versions").await, 1);
}
#[tokio::test]
async fn only_an_owner_reads_and_ends_the_permit_and_another_project_has_none() {
    let f = ready().await;
    let t = terms(&setup(&f).await);
    let action = OwnerAction::model_permit(t.clone()).unwrap();
    let id = f.prepare(&action).await;
    f.prove(&id).await;
    f.execute(&id, &action).await.unwrap();
    let editor = f.account(7, true).await;
    let ticket = f.invite(&editor, ProjectRole::Editor).await;
    f.redeem(&editor, &ticket).await.unwrap();
    let h = &editor.session.handle;
    let read = f.ctx(&editor.session, Operation::Read, 6);
    assert!(matches!(
        f.s.a
            .auth
            .model_setup(h, &f.project, Some(&access()), &read)
            .await,
        Ok(ArchiveRead::Denied)
    ));
    let write = f.ctx(&editor.session, Operation::Write, 6);
    assert!(
        f.s.a
            .auth
            .cancel_model_permit(h, &f.project, id.as_str(), &write)
            .await
            .is_err()
    );
    let other = ProjectId::new("project-b").unwrap();
    f.bind(&other).await;
    let mut c = f.s.a.store.pool.acquire().await.unwrap();
    let now = f.s.a.now();
    let key = &f.s.a.auth.key;
    assert!(
        permit::validate(&mut c, key, &other, &t, now)
            .await
            .is_err()
    );
    assert!(
        permit::latest(&mut c, key, &other, now)
            .await
            .unwrap()
            .is_null()
    );
    assert_eq!(price::list_digest().unwrap(), t.prices);
}
