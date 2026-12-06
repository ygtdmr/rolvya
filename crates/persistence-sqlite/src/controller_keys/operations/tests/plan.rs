//! RC-03 installed journey: real password login over the installed HTTPS
//! listener (fixture PKI only) -> authenticated project binding -> main planner
//! draft -> deliberate Owner review -> exact-action activation -> Owner budget
//! increase -> hand-off to the RC-02 control loop, whose admission fails closed
//! at the provider-verification gate until the RC-04 offline provider profile.
//! Synthetic planner and runtime only; no provider, cloud, Git or paid operation.
use super::tls::Browser;
use super::*;
use crate::controller_keys::{
    human_auth::sessions::https::BrowserAssets, worker_auth::https::tls::ServerIdentity,
};
use crate::finance::{FinancialCommand, FinancialRequest, OwnerProof};
use crate::orchestration::{
    planning::{PlanningAuthority, synthetic::SyntheticPlanner},
    runtime::{ProjectExecution, RuntimeAuthority, RuntimeConfig, RuntimeMode, RuntimeSupervisor},
};
use crate::resilience::{
    common,
    synthetic::{Authority, Finance, e, money},
};
use crate::worker_control::SyntheticProvider;
use reqwest::Method;
use rolvya_domain::ids::ProjectId;
use std::{collections::BTreeMap, sync::Arc, time::Duration};

const PROJECT: &str = "project-p";
const BASE: &str = "/api/control/v1/projects/project-p";

/// Test-only synthetic runtime for exactly the journey project.
struct Journey {
    project: ProjectId,
    authority: Arc<Authority>,
    adapter: Arc<SyntheticProvider>,
}
impl RuntimeAuthority for Journey {
    type Authority = Authority;
    type Adapter = SyntheticProvider;
    fn mode(&self) -> RuntimeMode {
        RuntimeMode::Synthetic
    }
    fn for_project(
        &self,
        project: &ProjectId,
        _: &crate::PrincipalId,
    ) -> Option<ProjectExecution<Authority, SyntheticProvider>> {
        (*project == self.project).then(|| ProjectExecution {
            authority: self.authority.clone(),
            adapter: self.adapter.clone(),
            coding: None,
        })
    }
}

/// Drives one shared exact-action ceremony (prepare -> password -> execute).
async fn ceremony(
    b: &mut Browser,
    path: &str,
    proposal: serde_json::Value,
    csrf: &str,
) -> (serde_json::Value, String) {
    let (status, prepared) = b
        .json(
            Method::POST,
            path,
            Some(serde_json::json!({"stage":"prepare","proposal":proposal})),
            Some(csrf),
        )
        .await;
    assert_eq!(status, 200, "{prepared}");
    let action = prepared["action"].as_str().unwrap().to_owned();
    let (status, proved) = b
        .json(
            Method::POST,
            path,
            Some(serde_json::json!({"stage":"password","proposal":proposal,"action":action,"password":"offline-unique-human-password","totp":null})),
            Some(csrf),
        )
        .await;
    assert_eq!(status, 200, "{proved}");
    assert!(proved["proofExpiresAt"].as_i64().is_some());
    let (status, committed) = b
        .json(
            Method::POST,
            path,
            Some(serde_json::json!({"stage":"execute","proposal":proposal,"action":action})),
            Some(csrf),
        )
        .await;
    assert_eq!(status, 200, "{committed}");
    assert_eq!(committed["state"], "committed");
    (committed, action)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn installed_owner_login_bind_plan_review_activate_and_loop_handoff() {
    let mut f = Fixture::new().await;
    f.initialize().await;
    let project = ProjectId::new(PROJECT).unwrap();
    f.op.store
        .create_project(&project, &common::owner())
        .await
        .unwrap();
    // Pre-human legacy history: a 1-minor-unit ceiling, below one synthetic
    // reservation (7). The browser cannot record an initial ceiling
    // (`expectedVersion` 0 is refused), only increase an existing one.
    f.op.store
        .apply_financial(
            &FinancialRequest {
                project: project.clone(),
                request_id: crate::RequestId::new("seed-ceiling").unwrap(),
                actor: common::owner(),
                reason: "Pre-human synthetic fixture ceiling; no real charge".into(),
                command: FinancialCommand::Approve {
                    expected_version: 0,
                    new_ceiling: money(1),
                    proof: OwnerProof {
                        reference: e("seed-ceiling-proof"),
                        verified_at: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_secs() as i64,
                    },
                },
            },
            &Finance,
        )
        .await
        .unwrap();
    let user = f.enroll().await;
    let approval =
        f.op.prepare_binding(&project, &user, "owner")
            .await
            .unwrap();
    f.op.close().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!(
        "https://localhost:{}",
        listener.local_addr().unwrap().port()
    );
    f.config.canonical_origin = base.clone();
    f.config.listen = listener.local_addr().unwrap();
    let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let der = certificate.cert.der().clone();
    let key = certificate.signing_key.serialize_der();
    write_private(&f.config.certificate_chain[0], &der);
    write_private(&f.config.tls_key, &key);
    let operator = HostOperator::open(f.config.clone()).await.unwrap();
    let store = operator.store.clone();
    let identity = ServerIdentity::fixture(
        vec![der.clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(key).into(),
    );
    let assets = BrowserAssets::load(&f.config.assets).await.unwrap();
    let planner = Arc::new(SyntheticPlanner::default());
    let supervisor = RuntimeSupervisor::new(
        store.clone(),
        Journey {
            project: project.clone(),
            authority: Arc::new(Authority::default()),
            adapter: Arc::new(SyntheticProvider::new(store.clone())),
        },
        crate::admission::SystemClock,
        RuntimeConfig {
            idle: Duration::from_millis(50),
            heartbeat: Duration::from_secs(1),
            max_backoff: Duration::from_millis(200),
            ..RuntimeConfig::default()
        },
    )
    .unwrap();
    let service = ControllerService::fixture_with(
        operator,
        identity,
        assets,
        supervisor,
        planner.clone() as Arc<dyn PlanningAuthority>,
    )
    .await
    .unwrap();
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
    let mut anonymous = Browser {
        client: client.clone(),
        base: base.clone(),
        cookies: BTreeMap::new(),
    };
    let mut owner = Browser {
        client,
        base,
        cookies: BTreeMap::new(),
    };
    let fp = "a".repeat(64);
    // Unauthenticated: no draft, review or activation.
    for (method, path, body) in [
        (
            Method::POST,
            format!("{BASE}/plan/draft"),
            Some(serde_json::json!({"goal":"g","confirm":true})),
        ),
        (Method::GET, format!("{BASE}/plan/review"), None),
        (Method::GET, format!("{BASE}/plan/conversations"), None),
        (
            Method::POST,
            format!("{BASE}/plan/conversations/delete"),
            Some(serde_json::json!({"planId":"main","version":1,"fingerprint":fp,"confirm":true})),
        ),
        (
            Method::POST,
            format!("{BASE}/plan/activation"),
            Some(
                serde_json::json!({"stage":"prepare","proposal":{"planId":"main","version":1,"fingerprint":fp,"confirm":true}}),
            ),
        ),
    ] {
        let status = anonymous.request(method, &path, body, None).await.status();
        assert!(
            status == 401 || status == 403,
            "{path} unauthenticated -> {status}"
        );
    }
    // Real password login over the installed HTTPS listener.
    owner.login().await;
    let (_, session) = owner
        .json(Method::GET, "/api/control/v1/auth/session", None, None)
        .await;
    let csrf = session["csrf"].as_str().unwrap().to_owned();
    // Authenticated but unbound: project access denied.
    let (status, _) = owner
        .json(
            Method::POST,
            &format!("{BASE}/plan/draft"),
            Some(serde_json::json!({"goal":"g","confirm":true})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 403);
    // Authenticated project binding with the host-prepared Owner approval.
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
    // Main planner draft; untrusted output validated by Rust and frozen.
    let (status, draft) = owner
        .json(
            Method::POST,
            &format!("{BASE}/plan/draft"),
            Some(serde_json::json!({"goal":"Deliver the reviewed synthetic goal","confirm":true})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200, "{draft}");
    assert_eq!(draft["state"], "draft");
    assert_eq!(draft["tasks"], 4);
    let fingerprint = draft["fingerprint"].as_str().unwrap().to_owned();
    assert_eq!(
        planner.requests.lock().unwrap()[0].goal,
        "Deliver the reviewed synthetic goal"
    );
    // Deliberate Owner review of the exact frozen graph, assignments and costs.
    let (status, review) = owner
        .json(Method::GET, &format!("{BASE}/plan/review"), None, None)
        .await;
    assert_eq!(status, 200, "{review}");
    assert_eq!(review["state"], "draft");
    assert_eq!(review["planning"], "synthetic");
    assert_eq!(review["fingerprint"], fingerprint.as_str());
    assert_eq!(review["tasks"].as_array().unwrap().len(), 4);
    assert_eq!(review["tasks"][3]["accessMode"], "api_key");
    assert_eq!(review["budget"]["ceiling"], "1");
    assert_eq!(review["budget"]["version"], 1);
    assert!(review["expected"]["total"].as_str().is_some());
    assert_eq!(review["head"], true);
    assert_eq!(review["goal"], "Deliver the reviewed synthetic goal");
    // RC-10 plan conversations: list, exact version read and reversible archive.
    let (status, list) = owner
        .json(
            Method::GET,
            &format!("{BASE}/plan/conversations"),
            None,
            None,
        )
        .await;
    assert_eq!(status, 200, "{list}");
    assert_eq!(list["canDraft"], true);
    assert_eq!(list["conversations"][0]["version"], 1);
    assert_eq!(
        list["conversations"][0]["goal"],
        "Deliver the reviewed synthetic goal"
    );
    let (status, exact) = owner
        .json(
            Method::GET,
            &format!("{BASE}/plan/review/main/1"),
            None,
            None,
        )
        .await;
    assert_eq!(
        (status, &exact["fingerprint"]),
        (200, &review["fingerprint"])
    );
    for bad in [
        "plan/review/main/01",
        "plan/review/main/+1",
        "plan/review/main",
    ] {
        let (status, _) = owner
            .json(Method::GET, &format!("{BASE}/{bad}"), None, None)
            .await;
        assert_eq!(status, 400, "{bad}");
    }
    let (status, _) = owner
        .json(
            Method::GET,
            &format!("{BASE}/plan/review/main/9"),
            None,
            None,
        )
        .await;
    assert_eq!(status, 404);
    for archived in [true, false] {
        let (status, body) = owner
            .json(
                Method::POST,
                &format!("{BASE}/plan/conversations/archive"),
                Some(serde_json::json!({"planId":"main","version":1,"archived":archived,"confirm":true})),
                Some(&csrf),
            )
            .await;
        assert_eq!(status, 200, "{body}");
    }
    // Deletion needs explicit confirmation and the exact fingerprint.
    for body in [
        serde_json::json!({"planId":"main","version":1,"fingerprint":fingerprint,"confirm":false}),
        serde_json::json!({"planId":"main","version":1,"fingerprint":fingerprint}),
    ] {
        let (status, _) = owner
            .json(
                Method::POST,
                &format!("{BASE}/plan/conversations/delete"),
                Some(body),
                Some(&csrf),
            )
            .await;
        assert_eq!(status, 400);
    }
    let (status, body) = owner
        .json(
            Method::POST,
            &format!("{BASE}/plan/conversations/delete"),
            Some(serde_json::json!({"planId":"main","version":1,"fingerprint":"b".repeat(64),"confirm":true})),
            Some(&csrf),
        )
        .await;
    assert_eq!(
        (status, &body["error"]),
        (409, &serde_json::json!("plan_head_changed"))
    );
    // Drafting created no activation or execution state.
    let count = |sql: &'static str| {
        let store = store.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .fetch_one(&store.pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(count("SELECT count(*) FROM activation_events").await, 0);
    // A substituted fingerprint cannot be prepared.
    let (status, _) = owner
        .json(
            Method::POST,
            &format!("{BASE}/plan/activation"),
            Some(serde_json::json!({"stage":"prepare","proposal":{"planId":"main","version":1,"fingerprint":fp,"confirm":true}})),
            Some(&csrf),
        )
        .await;
    assert_ne!(status, 200);
    // Exact-action activation with a fresh password proof.
    let proposal =
        serde_json::json!({"planId":"main","version":1,"fingerprint":fingerprint,"confirm":true});
    let (committed, action) = ceremony(
        &mut owner,
        &format!("{BASE}/plan/activation"),
        proposal.clone(),
        &csrf,
    )
    .await;
    assert!(committed["activationSequence"].as_i64().is_some());
    // Replaying the consumed Owner proof creates no second effect.
    let (status, _) = owner
        .json(
            Method::POST,
            &format!("{BASE}/plan/activation"),
            Some(serde_json::json!({"stage":"execute","proposal":proposal,"action":action})),
            Some(&csrf),
        )
        .await;
    assert_ne!(status, 200);
    let (status, recorded) = owner
        .json(
            Method::GET,
            &format!("{BASE}/plan/activation/{action}"),
            None,
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(recorded["state"], "committed");
    assert_eq!(
        recorded["activationSequence"],
        committed["activationSequence"]
    );
    assert_eq!(count("SELECT count(*) FROM activation_events").await, 1);
    // The frozen graph cannot be replaced after activation.
    let (status, _) = owner
        .json(
            Method::POST,
            &format!("{BASE}/plan/draft"),
            Some(serde_json::json!({"goal":"replace it","confirm":true})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 409);
    // Owner increases the ceiling through the existing exact-action ceremony.
    ceremony(
        &mut owner,
        &format!("{BASE}/budget"),
        serde_json::json!({"expectedVersion":1,"currency":"USD","previous":"1","total":"100","confirm":true}),
        &csrf,
    )
    .await;
    // Hand-off: the RC-02 loop keeps ticking over the activated plan.
    let ticks = || async {
        sqlx::query_scalar::<_, i64>("SELECT ticks FROM controller_runtime_heartbeat")
            .fetch_one(&store.pool)
            .await
            .unwrap()
    };
    let before = ticks().await;
    let mut after = before;
    for _ in 0..100 {
        after = ticks().await;
        if after >= before + 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(after >= before + 3, "control loop stopped ticking");
    // An initialized installation admits only through a registered, verified
    // provider connection (G1-11); there is none until the RC-04 offline
    // provider profile. Admission therefore fails closed at exactly that gate:
    // not authentication, activation, budget or graph state.
    assert_eq!(count("SELECT count(*) FROM task_attempts").await, 0);
    assert_eq!(count("SELECT count(*) FROM scheduler_events").await, 0);
    let authority = Authority::default();
    let pass = crate::orchestration::SyntheticCoordinator::open(
        store.clone(),
        &project,
        &authority,
        rolvya_plan_validator::Limits::default(),
    )
    .await
    .unwrap()
    .pass(
        &authority,
        &crate::admission::SystemClock,
        Default::default(),
    )
    .await
    .unwrap();
    assert!(pass.admitted.is_empty());
    let mut blocked: Vec<_> = pass
        .blocked
        .iter()
        .map(|b| {
            (
                b.task.task_id.as_str().to_owned(),
                format!("{:?}", b.reason),
            )
        })
        .collect();
    blocked.sort();
    assert_eq!(
        blocked,
        ["task-a", "task-b"]
            .map(|t| (
                t.to_owned(),
                "Admission(Provider(Eligibility(AwaitingProviderVerification)))".to_owned()
            ))
            .to_vec(),
        "only the provider-verification gate may block the ready leaves"
    );
    // The panel reads the activated plan from real controller data.
    let (status, snapshot) = owner
        .json(Method::GET, &format!("{BASE}/snapshot"), None, None)
        .await;
    assert_eq!(status, 200, "{snapshot}");
    assert!(
        serde_json::to_string(&snapshot)
            .unwrap()
            .contains(&fingerprint)
    );
    let _ = stop.send(());
    tokio::time::timeout(Duration::from_secs(20), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
