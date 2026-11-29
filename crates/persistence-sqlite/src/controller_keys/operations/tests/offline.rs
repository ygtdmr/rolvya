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

/// The installed offline service with a logged-in, bound Owner.
struct Journey {
    _fixture: Fixture,
    config: DeploymentConfig,
    store: crate::PlanStore,
    project: ProjectId,
    owner: Browser,
    csrf: String,
    draft: crate::controller_keys::provider_accounts::ConnectionDraft,
    accounts: Vec<crate::controller_keys::worker_auth::aws_fargate::AccountEnrollment>,
    binding: crate::controller_keys::github_app::RepositoryBinding,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<Result<(), OperationError>>,
}
impl Journey {
    async fn start() -> Self {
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
            let key =
                zeroize::Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(key));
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
        Self {
            _fixture: f,
            config,
            store,
            project,
            owner,
            csrf,
            draft,
            accounts,
            binding,
            stop,
            task,
        }
    }
    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(&self.store.pool)
            .await
            .unwrap()
    }
    async fn expect(&self, rows: &[(&'static str, i64)]) {
        for (sql, expected) in rows {
            assert_eq!(self.count(sql).await, *expected, "{sql}");
        }
    }
    async fn wait(&self, sql: &'static str, expected: i64) -> i64 {
        let mut n = 0;
        for _ in 0..600 {
            n = self.count(sql).await;
            if n == expected {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        n
    }
    /// Offline planner draft and exact-action activation.
    async fn plan(&mut self) {
        let (status, plan) = self
            .owner
            .json(
                Method::POST,
                &format!("{BASE}/plan/draft"),
                Some(serde_json::json!({"goal":"Offline-validation goal","confirm":true})),
                Some(&self.csrf),
            )
            .await;
        assert_eq!(status, 200, "{plan}");
        ceremony(
        &mut self.owner,
        &format!("{BASE}/plan/activation"),
        serde_json::json!({"planId":"main","version":1,"fingerprint":plan["fingerprint"],"confirm":true}),
        &self.csrf,
    )
    .await;
    }
    async fn provider(&mut self) {
        // Owner consent to the exact host-prepared connection.
        let (status, prepared) = self.owner
        .json(
            Method::POST,
            &format!("{BASE}/connections/provider/prepare"),
            Some(serde_json::json!({"change":{"operation":"enroll","draft":self.draft},"confirm":true})),
            Some(&self.csrf),
        )
        .await;
        assert_eq!(status, 200, "{prepared}");
        ceremony(
        &mut self.owner,
        &format!("{BASE}/connections/provider"),
        serde_json::json!({"proposal":prepared["proposal"],"digest":prepared["digest"],"confirm":true}),
        &self.csrf,
    )
    .await;
        // Offline entitlement verification through the installed verifier.
        let (status, verified) = self.owner
        .json(
            Method::POST,
            &format!("{BASE}/connections/provider/verify"),
            Some(serde_json::json!({"connection":"offline-connection","expectedVersion":1,"evidence":"offline-evidence-1"})),
            Some(&self.csrf),
        )
        .await;
        assert_eq!(status, 200, "{verified}");
    }
    async fn consent_accounts(&mut self) {
        for account in self.accounts.clone() {
            let (status, prepared) = self
                .owner
                .json(
                    Method::POST,
                    &format!("{BASE}/connections/aws/account/prepare"),
                    Some(serde_json::json!({"enrollment":account,"confirm":true})),
                    Some(&self.csrf),
                )
                .await;
            assert_eq!(status, 200, "{prepared}");
            ceremony(
            &mut self.owner,
            &format!("{BASE}/connections/aws/account"),
            serde_json::json!({"proposal":prepared["proposal"],"digest":prepared["digest"],"confirm":true}),
            &self.csrf,
        )
        .await;
        }
    }
    async fn consent_git(&mut self) {
        let (status, prepared) = self
            .owner
            .json(
                Method::POST,
                &format!("{BASE}/connections/github/repository/prepare"),
                Some(serde_json::json!({"binding":self.binding,"confirm":true})),
                Some(&self.csrf),
            )
            .await;
        assert_eq!(status, 200, "{prepared}");
        ceremony(
            &mut self.owner,
            &format!("{BASE}/connections/github/repository"),
            serde_json::json!({"proposal":prepared["proposal"],"digest":prepared["digest"],"confirm":true}),
            &self.csrf,
        )
        .await;
    }
    async fn finish(self) {
        let _ = self.stop.send(());
        tokio::time::timeout(Duration::from_secs(20), self.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_installed_journey_runs_the_plan_through_the_real_fargate_journal() {
    let mut j = Journey::start().await;
    j.plan().await;
    // Activated with a budget but no verified provider: nothing is admitted.
    tokio::time::sleep(Duration::from_millis(300)).await;
    j.expect(&[("SELECT count(*) FROM task_attempts", 0)]).await;
    j.provider().await;
    // Provider verified, but no AWS account consent: still nothing is admitted.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    j.expect(&[
        ("SELECT count(*) FROM task_attempts", 0),
        ("SELECT count(*) FROM aws_infrastructure_accounts", 0),
    ])
    .await;
    j.consent_accounts().await;
    // The installed loop admits, launches through the real Fargate journal, and
    // simulated tasks return results over the worker HTTPS listener.
    let accepted = j.wait("SELECT count(*) FROM task_acceptances", 4).await;
    let events: Vec<(String, String)> = sqlx::query_as(
        "SELECT attempt_id,kind FROM aws_execution_events ORDER BY attempt_id,revision",
    )
    .fetch_all(&j.store.pool)
    .await
    .unwrap();
    assert_eq!(accepted, 4, "three leaves and their group; {events:?}");
    j.expect(&[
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
    ])
    .await;
    let finance = j.store.financial_snapshot(&j.project).await.unwrap();
    assert_eq!(finance.uncertain_liabilities, 0);
    assert_eq!(
        finance.held.total().unwrap().minor_units(),
        21,
        "three admission holds of 7"
    );
    publish_through_simulated_github(&mut j).await;
    j.finish().await;
}

/// RC-04 PR 3b: a plan drafted under Git consent has coding leaves. They are
/// admitted only with the pinned source and every earlier gate, delivered over
/// the worker HTTPS listener, and never accepted without verification.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_installed_coding_work_is_pinned_delivered_and_never_self_accepted() {
    let mut j = Journey::start().await;
    j.consent_git().await;
    j.plan().await;
    j.expect(&[(
        "SELECT count(*) FROM tasks WHERE json_extract(definition,'$.acceptance_criteria[0]')='coding/independent-tests-v1'",
        2,
    )])
    .await;
    assert_eq!(j.wait("SELECT count(*) FROM coding_sources", 2).await, 2);
    // Pinned, but no provider or AWS consent: nothing is admitted.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    j.expect(&[("SELECT count(*) FROM task_attempts", 0)]).await;
    j.provider().await;
    j.consent_accounts().await;
    assert_eq!(j.wait("SELECT count(*) FROM coding_artifacts", 2).await, 2);
    let received =
        "SELECT count(*) FROM worker_sessions WHERE json_extract(state,'$.phase')='ResultReceived'";
    assert_eq!(j.wait(received, 2).await, 2);
    // Several passes over received results: still untrusted.
    tokio::time::sleep(Duration::from_millis(3000)).await;
    j.expect(&[
        ("SELECT count(*) FROM task_attempts", 2),
        ("SELECT count(*) FROM coding_work", 2),
        ("SELECT count(*) FROM worker_credentials", 2),
        (
            "SELECT count(*) FROM aws_protected_challenges WHERE state='consumed'",
            2,
        ),
        // No synthetic work, verification, acceptance or publication exists.
        ("SELECT count(*) FROM synthetic_jobs", 0),
        ("SELECT count(*) FROM coding_verifications", 0),
        ("SELECT count(*) FROM coding_verifier_executions", 0),
        ("SELECT count(*) FROM task_acceptances", 0),
        ("SELECT count(*) FROM git_publications", 0),
    ])
    .await;
    // The exact bounded edit, and nothing outside the planned path.
    let artifacts: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT content FROM coding_artifacts ORDER BY attempt_id")
            .fetch_all(&j.store.pool)
            .await
            .unwrap();
    let mut changes: Vec<(String, String)> = artifacts
        .iter()
        .flat_map(|raw| {
            let r: crate::orchestration::coding::CodingResult =
                serde_json::from_slice(raw).unwrap();
            r.changes
        })
        .map(|c| match c {
            crate::orchestration::coding::FileChange::Modify { path, content, .. } => {
                (path, content)
            }
            _ => panic!("unexpected change kind"),
        })
        .collect();
    changes.sort();
    assert_eq!(
        changes,
        [
            ("src/alpha.txt".to_owned(), "alpha=11\n".to_owned()),
            ("src/beta.txt".to_owned(), "beta=22\n".to_owned()),
        ]
    );
    let finance = j.store.financial_snapshot(&j.project).await.unwrap();
    assert_eq!(finance.held.total().unwrap().minor_units(), 14);
    assert_eq!(finance.uncertain_liabilities, 0);
    j.finish().await;
}

/// RC-04 PR 3a: Owner consent over installed HTTPS, then the real publisher (App
/// JWT from the Broker, scoped tokens, pinned read, journal) over the simulator.
async fn publish_through_simulated_github(j: &mut Journey) {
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
    let project = &j.project.clone();
    let op = HostOperator::open(j.config.clone()).await.unwrap();
    let world = Arc::new(OfflineGitHub::default());
    let remote = GitHubRemote::open_offline(&op.bootstrap, world.clone())
        .await
        .unwrap();
    // No consent: neither registration nor any remote use.
    assert_eq!(
        remote.offline_register(project).await,
        Err(GitError::Denied)
    );
    j.consent_git().await;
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
