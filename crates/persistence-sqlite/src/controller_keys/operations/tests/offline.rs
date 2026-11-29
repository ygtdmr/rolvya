//! RC-04 PR 1: the real `ControllerService::prepare_offline` composition admits
//! the first task through the production registry, ledger and admission after
//! host credential intake, Owner consent and offline verification. Offline
//! identities only; no network beyond the loopback listener.
use super::tls::Browser;
use super::*;
use crate::finance::{FinancialCommand, FinancialRequest, OwnerProof};
use crate::resilience::{
    common,
    synthetic::{Finance, e, money},
};
use reqwest::Method;
use rolvya_domain::ids::ProjectId;
use std::{collections::BTreeMap, time::Duration};

const PROJECT: &str = "project-o";
const BASE: &str = "/api/control/v1/projects/project-o";

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
async fn ceremony(
    b: &mut Browser,
    path: &str,
    proposal: serde_json::Value,
    csrf: &str,
) -> serde_json::Value {
    let (status, prepared) = b
        .json(
            Method::POST,
            path,
            Some(serde_json::json!({"stage":"prepare","proposal":proposal})),
            Some(csrf),
        )
        .await;
    assert_eq!(status, 200, "{path} prepare {prepared}");
    let action = prepared["action"].as_str().unwrap().to_owned();
    let (status, proved) = b
        .json(
            Method::POST,
            path,
            Some(serde_json::json!({"stage":"password","proposal":proposal,"action":action,"password":"offline-unique-human-password","totp":null})),
            Some(csrf),
        )
        .await;
    assert_eq!(status, 200, "{path} proof {proved}");
    let (status, committed) = b
        .json(
            Method::POST,
            path,
            Some(serde_json::json!({"stage":"execute","proposal":proposal,"action":action})),
            Some(csrf),
        )
        .await;
    assert_eq!(status, 200, "{path} execute {committed}");
    committed
}

#[test]
fn offline_marker_is_loopback_only() {
    let mut c = config();
    assert!(!c.is_offline_validation());
    c.offline_validation = true;
    // The fixture origin is a public host name: refused for an offline run.
    assert_eq!(c.validate(), Err(OperationError::InvalidConfiguration));
    c.canonical_origin = "https://localhost:8443".into();
    assert_eq!(c.validate(), Ok(()));
    let mut public = c.clone();
    public.listen = "0.0.0.0:8443".parse().unwrap();
    assert_eq!(public.validate(), Err(OperationError::InvalidConfiguration));
    let mut support = c.clone();
    support.support_url = Some("https://support.example.org/".into());
    assert_eq!(
        support.validate(),
        Err(OperationError::InvalidConfiguration)
    );
    assert!(c.is_offline_validation());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_profile_admits_first_task_through_verified_provider_connection() {
    let f = Fixture::new().await;
    f.initialize().await;
    let project = ProjectId::new(PROJECT).unwrap();
    f.op.store
        .create_project(&project, &common::owner())
        .await
        .unwrap();
    // Pre-human legacy history: the browser cannot record an initial ceiling.
    f.op.store
        .apply_financial(
            &FinancialRequest {
                project: project.clone(),
                request_id: crate::RequestId::new("seed-ceiling").unwrap(),
                actor: common::owner(),
                reason: "Pre-human offline fixture ceiling; no real charge".into(),
                command: FinancialCommand::Approve {
                    expected_version: 0,
                    new_ceiling: money(100),
                    proof: OwnerProof {
                        reference: e("seed-ceiling-proof"),
                        verified_at: now(),
                    },
                },
            },
            &Finance,
        )
        .await
        .unwrap();
    let user = f.enroll().await;
    f.op.close().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!(
        "https://localhost:{}",
        listener.local_addr().unwrap().port()
    );
    let mut config = f.config.clone();
    config.offline_validation = true;
    config.canonical_origin = base.clone();
    config.listen = listener.local_addr().unwrap();
    let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let der = certificate.cert.der().clone();
    write_private(&config.certificate_chain[0], &der);
    write_private(&config.tls_key, &certificate.signing_key.serialize_der());
    // The production entry point refuses the offline configuration.
    // Exact reason required: the fixture's untrusted CA and storage would make
    // `prepare` fail anyway, so a bare `is_err` proves nothing about the marker.
    assert_eq!(
        ControllerService::prepare(config.clone()).await.err(),
        Some(OperationError::InvalidConfiguration)
    );
    // And the reverse: the offline composition refuses a production config.
    let mut production = config.clone();
    production.offline_validation = false;
    assert_eq!(
        ControllerService::prepare_offline(production).await.err(),
        Some(OperationError::InvalidConfiguration)
    );
    let op = HostOperator::open(config.clone()).await.unwrap();
    let approval = op.prepare_binding(&project, &user, "owner").await.unwrap();
    // Host credential intake: the secret never transits a browser.
    let draft = op
        .offline_provider_intake(
            &project,
            &crate::RequestId::new("intake-1").unwrap(),
            crate::secret_broker::SecretValue::new(b"offline-provider-key".to_vec()).unwrap(),
        )
        .await
        .unwrap();
    op.close().await;
    let store = HostOperator::open(config.clone())
        .await
        .unwrap()
        .store
        .clone();
    let service = ControllerService::prepare_offline(config).await.unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .tls_backend_preconfigured(
            (*crate::controller_keys::worker_auth::https::tls::fixture_client(der)).clone(),
        )
        .build()
        .unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(service.serve_listener(listener, async {
        let _ = stopped.await;
    }));
    let count = |sql: &'static str| {
        let store = store.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .fetch_one(&store.pool)
                .await
                .unwrap()
        }
    };
    let mut owner = Browser {
        client,
        base,
        cookies: BTreeMap::new(),
    };
    owner.login().await;
    let (_, session) = owner
        .json(Method::GET, "/api/control/v1/auth/session", None, None)
        .await;
    let csrf = session["csrf"].as_str().unwrap().to_owned();
    assert_eq!(
        owner
            .json(
                Method::POST,
                "/api/control/v1/auth/project-binding",
                Some(serde_json::json!({"approval":approval.id,"confirm":true})),
                Some(&csrf)
            )
            .await
            .0,
        200
    );
    // Offline planner draft and exact-action activation.
    let (status, plan) = owner
        .json(
            Method::POST,
            &format!("{BASE}/plan/draft"),
            Some(serde_json::json!({"goal":"Offline-validation goal","confirm":true})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200, "{plan}");
    ceremony(
        &mut owner,
        &format!("{BASE}/plan/activation"),
        serde_json::json!({"planId":"main","version":1,"fingerprint":plan["fingerprint"],"confirm":true}),
        &csrf,
    )
    .await;
    // Activated with a budget but no verified provider: nothing is admitted.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(count("SELECT count(*) FROM task_attempts").await, 0);
    // Owner consent to the exact host-prepared connection.
    let (status, prepared) = owner
        .json(
            Method::POST,
            &format!("{BASE}/connections/provider/prepare"),
            Some(serde_json::json!({"change":{"operation":"enroll","draft":draft},"confirm":true})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200, "{prepared}");
    ceremony(
        &mut owner,
        &format!("{BASE}/connections/provider"),
        serde_json::json!({"proposal":prepared["proposal"],"digest":prepared["digest"],"confirm":true}),
        &csrf,
    )
    .await;
    // Offline entitlement verification through the installed verifier.
    let (status, verified) = owner
        .json(
            Method::POST,
            &format!("{BASE}/connections/provider/verify"),
            Some(serde_json::json!({"connection":"offline-connection","expectedVersion":1,"evidence":"offline-evidence-1"})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200, "{verified}");
    // The RC-02 loop now admits the first task through production admission.
    let mut admitted = 0;
    for _ in 0..100 {
        admitted = count("SELECT count(*) FROM task_attempts").await;
        if admitted > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(admitted > 0, "offline profile admitted no task");
    // The real ledger holds the reservation; the provider registry reserved capacity.
    assert!(count("SELECT count(*) FROM provider_capacity_reservations").await > 0);
    assert!(count("SELECT count(*) FROM financial_events").await >= 2);
    let _ = stop.send(());
    tokio::time::timeout(Duration::from_secs(20), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
