//! RC-04 PR 1 and 2b: the real `ControllerService::prepare_offline` composition
//! admits the plan through the production registry, ledger and admission, then
//! runs it through the real Fargate journal, protected bootstrap and worker HTTPS
//! listener over the network-free AWS simulator. Offline identities only; no
//! network beyond the two loopback listeners.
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
async fn offline_installed_journey_runs_the_plan_through_the_real_fargate_journal() {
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
    let accounts = op
        .offline_aws_intake(&project, &crate::RequestId::new("intake-aws").unwrap())
        .await
        .unwrap();
    assert_eq!(accounts.len(), 3);
    let (pkcs8, _) = crate::controller_keys::github_app::signing_key_fixture();
    let intake = |request: &str, key: &[u8]| {
        use base64::Engine as _;
        let key = zeroize::Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(key));
        let (op, project) = (&op, &project);
        let request = crate::RequestId::new(request).unwrap();
        async move { op.offline_git_intake(project, &request, key).await }
    };
    // Not a private key: nothing is stored.
    assert_eq!(
        intake("intake-git-bad", b"not a key").await.err(),
        Some(OperationError::InvalidConfiguration)
    );
    let binding = intake("intake-git", &pkcs8).await.unwrap();
    // A repeated intake cannot replace the stored key.
    assert!(intake("intake-git-again", &pkcs8).await.is_err());
    op.close().await;
    let store = HostOperator::open(config.clone())
        .await
        .unwrap()
        .store
        .clone();
    let service = ControllerService::prepare_offline(config.clone())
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
    // Provider verified, but no AWS account consent: still nothing is admitted.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(count("SELECT count(*) FROM task_attempts").await, 0);
    assert_eq!(
        count("SELECT count(*) FROM aws_infrastructure_accounts").await,
        0
    );
    for account in &accounts {
        let (status, prepared) = owner
            .json(
                Method::POST,
                &format!("{BASE}/connections/aws/account/prepare"),
                Some(serde_json::json!({"enrollment":account,"confirm":true})),
                Some(&csrf),
            )
            .await;
        assert_eq!(status, 200, "{prepared}");
        ceremony(
            &mut owner,
            &format!("{BASE}/connections/aws/account"),
            serde_json::json!({"proposal":prepared["proposal"],"digest":prepared["digest"],"confirm":true}),
            &csrf,
        )
        .await;
    }
    // The installed loop admits, launches through the real Fargate journal, and
    // simulated tasks return results over the worker HTTPS listener.
    let mut accepted = 0;
    for _ in 0..600 {
        accepted = count("SELECT count(*) FROM task_acceptances").await;
        if accepted == 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let events: Vec<(String, String)> = sqlx::query_as(
        "SELECT attempt_id,kind FROM aws_execution_events ORDER BY attempt_id,revision",
    )
    .fetch_all(&store.pool)
    .await
    .unwrap();
    assert_eq!(accepted, 4, "three leaves and their group; {events:?}");
    for (sql, expected) in [
        ("SELECT count(*) FROM task_attempts", 3),
        (
            "SELECT count(*) FROM aws_launch_requests WHERE purpose='coding'",
            3,
        ),
        (
            "SELECT count(*) FROM aws_execution_events WHERE kind='receipt'",
            3,
        ),
        ("SELECT count(*) FROM aws_execution_bindings", 3),
        ("SELECT count(*) FROM aws_attempt_roles", 3),
        (
            "SELECT count(*) FROM aws_protected_challenges WHERE state='consumed'",
            3,
        ),
        ("SELECT count(*) FROM worker_credentials", 3),
        (
            "SELECT count(*) FROM aws_lifecycle_credential_uses WHERE operation='launch_execution'",
            3,
        ),
        (
            "SELECT count(*) FROM aws_credential_uses WHERE operation='protected_delivery'",
            3,
        ),
        // The loop never played the worker: no synthetic event was delivered by it.
        (
            "SELECT count(*) FROM synthetic_worker_events WHERE delivery<>'pending'",
            0,
        ),
        // Nothing was settled or released: no external cost evidence exists.
        ("SELECT count(*) FROM provider_capacity_reservations", 3),
        (
            "SELECT count(*) FROM provider_qualification_evidence WHERE json_extract(record,'$.origin')<>'simulation'",
            0,
        ),
    ] {
        assert_eq!(count(sql).await, expected, "{sql}");
    }
    let finance = store.financial_snapshot(&project).await.unwrap();
    assert_eq!(finance.uncertain_liabilities, 0);
    assert_eq!(
        finance.held.total().unwrap().minor_units(),
        21,
        "three admission holds of 7"
    );
    publish_through_simulated_github(&config, &project, &mut owner, &csrf, &binding).await;
    let _ = stop.send(());
    tokio::time::timeout(Duration::from_secs(20), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

/// RC-04 PR 3a: Owner consent over installed HTTPS, then the real publisher (App
/// JWT from the Broker, scoped tokens, pinned read, journal) over the simulator.
async fn publish_through_simulated_github(
    config: &DeploymentConfig,
    project: &ProjectId,
    owner: &mut Browser,
    csrf: &str,
    binding: &crate::controller_keys::github_app::RepositoryBinding,
) {
    use crate::{
        admission::LeaseRef,
        controller_keys::{
            github_app::{
                GitError, GitHubRemote, PublicationState, RemoteGit,
                offline::{FILES, OfflineGitHub},
            },
            provider_accounts::ProviderRegistry,
        },
        offline::OfflineWorkerPolicy,
        orchestration::SyntheticCoordinator,
    };
    use rolvya_domain::{
        ids::{AttemptId, TaskId},
        plan::TaskRef,
    };
    use std::sync::Arc;
    let op = HostOperator::open(config.clone()).await.unwrap();
    let world = Arc::new(OfflineGitHub::default());
    let remote = GitHubRemote::open_offline(&op.bootstrap, world.clone())
        .await
        .unwrap();
    // No consent: neither registration nor any remote use.
    assert_eq!(
        remote.offline_register(project).await,
        Err(GitError::Denied)
    );
    let (status, prepared) = owner
        .json(
            Method::POST,
            &format!("{BASE}/connections/github/repository/prepare"),
            Some(serde_json::json!({"binding":binding,"confirm":true})),
            Some(csrf),
        )
        .await;
    assert_eq!(status, 200, "{prepared}");
    ceremony(
        owner,
        &format!("{BASE}/connections/github/repository"),
        serde_json::json!({"proposal":prepared["proposal"],"digest":prepared["digest"],"confirm":true}),
        csrf,
    )
    .await;
    remote.offline_register(project).await.unwrap();
    let base = world.head(project).unwrap();
    let source = remote.read_pinned(project, &base).await.unwrap();
    assert_eq!(
        source
            .files
            .iter()
            .map(|f| (f.path.as_str(), std::str::from_utf8(&f.bytes).unwrap()))
            .collect::<Vec<_>>(),
        FILES
    );
    // Production stays closed even with a consented binding.
    assert_eq!(
        GitHubRemote::open(&op.bootstrap)
            .await
            .unwrap()
            .read_pinned(project, &base)
            .await
            .err(),
        Some(GitError::LiveIntegrationDisabled)
    );
    let policy = OfflineWorkerPolicy::new(Arc::new(
        ProviderRegistry::open_offline(&op.bootstrap).await.unwrap(),
    ));
    let co = SyntheticCoordinator::open(
        op.store.clone(),
        project,
        &policy,
        rolvya_plan_validator::Limits::default(),
    )
    .await
    .unwrap();
    let (attempt, epoch): (String, i64) =
        sqlx::query_as("SELECT attempt_id,epoch FROM task_attempts WHERE task_id='task-a'")
            .fetch_one(&op.store.pool)
            .await
            .unwrap();
    let lease = LeaseRef {
        task: TaskRef {
            plan: co.plan_key().clone(),
            task_id: TaskId::new("task-a").unwrap(),
        },
        attempt_id: AttemptId::new(attempt).unwrap(),
        epoch: epoch as u64,
    };
    // Outside the consented prefix.
    assert_eq!(
        remote
            .prepare(&co, &lease, &base, "docs/artifact.json")
            .await
            .err(),
        Some(GitError::Denied)
    );
    let prepared = remote
        .prepare(&co, &lease, &base, "src/artifact.json")
        .await
        .unwrap();
    assert_eq!(prepared.state, PublicationState::Prepared);
    let published = remote
        .publish(&co, project, &prepared.operation)
        .await
        .unwrap();
    assert_eq!(published.state, PublicationState::Published);
    assert_eq!(published.commit, prepared.commit);
    let again = remote
        .publish(&co, project, &prepared.operation)
        .await
        .unwrap();
    assert_eq!(again, published);
    assert_eq!(
        remote
            .create_pull_request(&co, project, &prepared.operation)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        world.head(project).unwrap(),
        base,
        "the source branch is never written"
    );
    // A restarted simulator lost the ref: the journal reports the remote truth
    // and never repeats the write.
    let empty = Arc::new(OfflineGitHub::default());
    let restarted = GitHubRemote::open_offline(&op.bootstrap, empty.clone())
        .await
        .unwrap();
    restarted.offline_register(project).await.unwrap();
    assert_eq!(
        restarted
            .publish(&co, project, &prepared.operation)
            .await
            .unwrap()
            .state,
        PublicationState::Unknown
    );
    op.close().await;
}
