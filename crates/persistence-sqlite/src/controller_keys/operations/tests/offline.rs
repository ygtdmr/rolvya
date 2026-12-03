//! RC-04 PR 1 and 2b: the real `ControllerService::prepare_offline` composition
//! admits the plan through the production registry, ledger and admission, then
//! runs it through the real Fargate journal, protected bootstrap and worker HTTPS
//! listener over the network-free AWS simulator. Offline identities only; no
//! network beyond the two loopback listeners.
use super::tls::Browser;
use super::*;
use crate::resilience::common;
use reqwest::Method;
use rolvya_domain::ids::ProjectId;
use std::{collections::BTreeMap, time::Duration};

const PROJECT: &str = "project-o";
const BASE: &str = "/api/control/v1/projects/project-o";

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

#[test]
fn offline_mail_is_loopback_only_and_needs_the_offline_marker() {
    use crate::controller_keys::human_auth::operational_mail::{OfflineMail, SmtpConfiguration};
    let mut c = config();
    c.canonical_origin = "https://localhost:8443".into();
    let mail = OfflineMail {
        smtp: SmtpConfiguration {
            host: "localhost".into(),
            port: 2465,
            username: "offline-sender".into(),
            sender: "control@example.test".into(),
            credential_file: "/etc/rolvya/smtp.secret".into(),
            delivery_public_key: "/etc/rolvya/delivery.pub".into(),
            delivery_key_sha256: "00".repeat(32),
            provider_id: "offline-smtp".into(),
        },
        ca_certificate: "/etc/rolvya/mail-ca.der".into(),
    };
    c.offline_email = Some(mail.clone());
    // Without the marker the field is refused.
    assert_eq!(c.validate(), Err(OperationError::InvalidConfiguration));
    c.offline_validation = true;
    assert_eq!(c.validate(), Ok(()));
    let invalid = |change: &dyn Fn(&mut OfflineMail)| {
        let mut bad = c.clone();
        change(bad.offline_email.as_mut().unwrap());
        assert_eq!(bad.validate(), Err(OperationError::InvalidConfiguration));
    };
    invalid(&|m| m.smtp.host = "mail.example.test".into());
    invalid(&|m| m.smtp.host = "127.0.0.1".into());
    invalid(&|m| m.smtp.port = 465);
    invalid(&|m| m.ca_certificate = "mail-ca.der".into());
    invalid(&|m| m.ca_certificate = "/var/lib/rolvya-keys/mail-ca.der".into());
    invalid(&|m| m.smtp.credential_file = "/srv/rolvya-backups/smtp.secret".into());
    invalid(&|m| m.smtp.sender = "not an address".into());
    // The production mail field stays refused in an offline run.
    let mut both = c.clone();
    both.email = Some(mail.smtp.clone());
    assert_eq!(both.validate(), Err(OperationError::InvalidConfiguration));
    // A production `SmtpConfiguration` never accepts the loopback receiver.
    assert!(mail.smtp.validate().is_err());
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
        let mut offline = f.config.clone();
        offline.offline_validation = true;
        offline.canonical_origin = "https://localhost:8443".into();
        // A production configuration cannot record one, in any build.
        assert_eq!(
            f.op.offline_project_intake(&project, 100).await.err(),
            Some(OperationError::InvalidConfiguration)
        );
        let op = HostOperator::open(offline).await.unwrap();
        for bad in [0, -1, 10_001] {
            assert_eq!(
                op.offline_project_intake(&project, bad).await.err(),
                Some(OperationError::InvalidConfiguration)
            );
        }
        op.offline_project_intake(&project, 100).await.unwrap();
        let foreign = ProjectId::new("project-foreign").unwrap();
        op.store
            .create_project(&foreign, &common::owner())
            .await
            .unwrap();
        for existing in [&project, &foreign] {
            assert_eq!(
                op.offline_project_intake(existing, 100).await.err(),
                Some(OperationError::Unauthorized)
            );
        }
        op.close().await;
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
        // After the first human no ceiling can be recorded here, and no row is left.
        let late = ProjectId::new("project-late").unwrap();
        assert_eq!(
            op.offline_project_intake(&late, 100).await.err(),
            Some(OperationError::Unauthorized)
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM projects")
                .fetch_one(&op.store.pool)
                .await
                .unwrap(),
            2
        );
        let approval = op
            .prepare_binding(&project, &user, "offline-project-owner")
            .await
            .unwrap();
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
        assert_eq!(
            accounts.len(),
            6,
            "three tasks, one retry and two verifiers"
        );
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
    async fn draft(&mut self) -> (u16, serde_json::Value) {
        self.owner
            .json(
                Method::POST,
                &format!("{BASE}/plan/draft"),
                Some(serde_json::json!({"goal":"Offline-validation goal","confirm":true})),
                Some(&self.csrf),
            )
            .await
    }
    /// Offline planner draft and exact-action activation.
    async fn plan(&mut self) {
        let (status, plan) = self.draft().await;
        assert_eq!(status, 200, "{plan}");
        ceremony(
        &mut self.owner,
        &format!("{BASE}/plan/activation"),
        serde_json::json!({"planId":"main","version":1,"fingerprint":plan["fingerprint"],"confirm":true}),
        &self.csrf,
    )
    .await;
    }
    async fn change_provider(&mut self, change: serde_json::Value) {
        let (status, prepared) = self
            .owner
            .json(
                Method::POST,
                &format!("{BASE}/connections/provider/prepare"),
                Some(serde_json::json!({"change":change,"confirm":true})),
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
    }
    async fn provider(&mut self) {
        // Owner consent to the exact host-prepared connection.
        let change = serde_json::json!({"operation":"enroll","draft":self.draft});
        self.change_provider(change).await;
        // Consented but not verified: still no draft.
        assert_eq!(self.draft().await.0, 503);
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
    /// Owner consent to the enrollments of one purpose: `offline-aws-` workers or
    /// `offline-verifier-` independent verifiers.
    async fn consent_accounts(&mut self, purpose: &str) {
        for account in self.accounts.clone() {
            if !account.account_ref.as_str().starts_with(purpose) {
                continue;
            }
            self.consent_account(account).await;
        }
    }
    async fn consent_account(
        &mut self,
        account: crate::controller_keys::worker_auth::aws_fargate::AccountEnrollment,
    ) {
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
    /// Every hold closed by exactly one invoice each, nothing uncertain.
    async fn settled(&self, attempts: i64, spent: i64) {
        assert_eq!(
            self.wait(
                "SELECT count(*) FROM provider_capacity_reservations WHERE state='released'",
                attempts
            )
            .await,
            attempts
        );
        self.expect(&[
            (
                "SELECT count(*) FROM financial_events WHERE kind='reconcile'",
                attempts,
            ),
            (
                "SELECT count(*) FROM dispatch_operations WHERE state='finished'",
                attempts,
            ),
        ])
        .await;
        let finance = self.store.financial_snapshot(&self.project).await.unwrap();
        let minor = |c: rolvya_domain::money::CostBreakdown| c.total().unwrap().minor_units();
        assert_eq!((minor(finance.held), minor(finance.settled)), (0, spent));
        assert_eq!(finance.uncertain_liabilities, 0);
    }
    /// Stops the service and starts another process' worth of it on the same disk.
    async fn restart(&mut self) {
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let _ = std::mem::replace(&mut self.stop, stop).send(());
        let service = ControllerService::prepare_offline(self.config.clone())
            .await
            .unwrap();
        let listener = loop {
            match tokio::net::TcpListener::bind(self.config.listen).await {
                Ok(listener) => break listener,
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        };
        let task = tokio::spawn(service.serve_listener(listener, async {
            let _ = stopped.await;
        }));
        tokio::time::timeout(
            Duration::from_secs(20),
            std::mem::replace(&mut self.task, task),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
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
    // The planner needs the consented, verified provider: no draft, no key use.
    assert_eq!(j.draft().await.0, 503);
    j.expect(&[
        ("SELECT count(*) FROM plan_versions", 0),
        (
            "SELECT count(*) FROM secret_events WHERE request_id LIKE 'planner-%'",
            0,
        ),
    ])
    .await;
    j.provider().await;
    j.plan().await;
    // One audited key use per draft, and no money moved.
    j.expect(&[
        (
            "SELECT count(*) FROM secret_events WHERE request_id LIKE 'planner-%' AND outcome='accepted' AND record_id='offline-credential'",
            1,
        ),
        (
            "SELECT count(*) FROM financial_events WHERE kind<>'approval'",
            0,
        ),
    ])
    .await;
    // Provider verified, but no AWS account consent: still nothing is admitted.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    j.expect(&[
        ("SELECT count(*) FROM task_attempts", 0),
        ("SELECT count(*) FROM aws_infrastructure_accounts", 0),
    ])
    .await;
    j.consent_accounts("offline-aws-").await;
    // The installed loop admits, launches through the real Fargate journal, and
    // simulated tasks return results over the worker HTTPS listener.
    // RC-05: the dependent leaf's first worker fails transiently. The attempt is
    // fenced, its stopped task observed and its invoice settled, and its retry is
    // recorded as eligible. Without consent to the retry's account it stays there.
    assert_eq!(j.wait("SELECT count(*) FROM task_acceptances", 3).await, 3);
    assert_eq!(j.wait("SELECT count(*) FROM attempt_recovery", 1).await, 1);
    j.settled(3, 6).await;
    tokio::time::sleep(Duration::from_secs(14)).await;
    j.expect(&[
        ("SELECT count(*) FROM attempt_recovery WHERE not_before>unixepoch()", 0),
        ("SELECT count(*) FROM task_attempts", 3),
        ("SELECT count(*) FROM task_acceptances", 3),
        (
            "SELECT count(*) FROM task_attempts a JOIN attempt_states s USING(project_id,attempt_id) WHERE a.task_id='task-c' AND s.state='fenced'",
            1,
        ),
        (
            "SELECT count(*) FROM worker_sessions WHERE state LIKE '%\"transient\"%'",
            1,
        ),
    ])
    .await;
    j.consent_accounts("offline-retry-").await;
    let accepted = j.wait("SELECT count(*) FROM task_acceptances", 4).await;
    let events: Vec<(String, String)> = sqlx::query_as(
        "SELECT attempt_id,kind FROM aws_execution_events ORDER BY attempt_id,revision",
    )
    .fetch_all(&j.store.pool)
    .await
    .unwrap();
    assert_eq!(accepted, 4, "three leaves and their group; {events:?}");
    j.expect(&[
        ("SELECT count(*) FROM task_attempts", 4),
        (
            "SELECT count(*) FROM aws_launch_requests WHERE purpose='coding'",
            4,
        ),
        (
            "SELECT count(*) FROM aws_execution_events WHERE kind='receipt'",
            4,
        ),
        ("SELECT count(*) FROM aws_execution_bindings", 4),
        ("SELECT count(*) FROM aws_attempt_roles", 4),
        (
            "SELECT count(*) FROM aws_protected_challenges WHERE state='consumed'",
            4,
        ),
        ("SELECT count(*) FROM worker_credentials", 4),
        (
            "SELECT count(*) FROM aws_lifecycle_credential_uses WHERE operation='launch_execution'",
            4,
        ),
        (
            "SELECT count(*) FROM aws_credential_uses WHERE operation='protected_delivery'",
            4,
        ),
        // Each attempt, the retry included, has its own role and secret, and the
        // retry was admitted only after the recorded delay.
        (
            "SELECT count(DISTINCT json_extract(record,'$.workload.task_role')) FROM aws_launch_requests",
            4,
        ),
        (
            "SELECT count(DISTINCT json_extract(record,'$.bootstrap.secret')) FROM aws_launch_requests",
            4,
        ),
        (
            "SELECT count(*) FROM task_attempts a JOIN attempt_recovery r ON r.project_id=a.project_id AND r.attempt_id<>a.attempt_id WHERE a.task_id='task-c' AND a.admitted_at>=r.not_before",
            1,
        ),
        (
            "SELECT count(*) FROM aws_launch_requests WHERE account_ref='offline-retry-task-c'",
            1,
        ),
        // The loop never played the worker: no synthetic event was delivered by it.
        (
            "SELECT count(*) FROM synthetic_worker_events WHERE delivery<>'pending'",
            0,
        ),
        ("SELECT count(*) FROM provider_capacity_reservations", 4),
        (
            "SELECT count(*) FROM provider_qualification_evidence WHERE json_extract(record,'$.origin')<>'simulation'",
            0,
        ),
    ])
    .await;
    // Simulated invoices of 2 settle the four holds of 7 and release the rest.
    j.settled(4, 8).await;
    publish_through_simulated_github(&mut j).await;
    planner_authority_is_current_before_and_after_the_call(&j).await;
    j.finish().await;
}

/// RC-04 PR 3b: a plan drafted under Git consent has coding leaves. They are
/// admitted only with the pinned source and every earlier gate, delivered over
/// the worker HTTPS listener, and never accepted without verification.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_installed_coding_work_is_pinned_delivered_and_never_self_accepted() {
    let mut j = Journey::start().await;
    j.consent_git().await;
    j.provider().await;
    j.plan().await;
    j.expect(&[(
        "SELECT count(*) FROM tasks WHERE json_extract(definition,'$.acceptance_criteria[0]')='coding/independent-tests-v1'",
        2,
    )])
    .await;
    assert_eq!(j.wait("SELECT count(*) FROM coding_sources", 2).await, 2);
    // Pinned, but no AWS consent: nothing is admitted.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    j.expect(&[("SELECT count(*) FROM task_attempts", 0)]).await;
    j.consent_accounts("offline-aws-").await;
    assert_eq!(j.wait("SELECT count(*) FROM coding_artifacts", 2).await, 2);
    let received =
        "SELECT count(*) FROM worker_sessions WHERE json_extract(state,'$.phase')='ResultReceived'";
    assert_eq!(j.wait(received, 2).await, 2);
    // No consent to the verifiers' accounts: several passes over received results
    // leave them untrusted.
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
    // The workers stopped, but an unaccepted attempt is never settled.
    j.expect(&[
        (
            "SELECT count(*) FROM financial_events WHERE kind='reconcile'",
            0,
        ),
        (
            "SELECT count(*) FROM provider_capacity_reservations WHERE state='held'",
            2,
        ),
    ])
    .await;
    // Waiting for consent spent no attempt: a later consent still verifies.
    j.consent_accounts("offline-verifier-").await;
    j.consent_accounts("offline-retry-").await;
    assert_eq!(j.wait("SELECT count(*) FROM task_acceptances", 4).await, 4);
    j.finish().await;
}

/// RC-04 PR 5: after a restart the simulators know nothing, so an ended attempt has
/// no billing evidence. Its hold stays, and no uncertainty is invented either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_settlement_without_provider_evidence_keeps_every_hold() {
    struct FenceOnly;
    impl rolvya_plan_validator::AssignmentPolicy for FenceOnly {
        fn check(
            &self,
            _: &rolvya_domain::plan::ExecutionAssignment,
        ) -> Result<(), rolvya_plan_validator::AssignmentDenial> {
            Ok(())
        }
    }
    impl crate::admission::SchedulerPolicy for FenceOnly {
        fn permits(
            &self,
            _: &crate::PrincipalId,
            a: crate::admission::SchedulerAction<'_>,
            _: i64,
        ) -> bool {
            matches!(a, crate::admission::SchedulerAction::Fence(_))
        }
    }
    let mut j = Journey::start().await;
    j.consent_git().await;
    j.provider().await;
    j.plan().await;
    j.consent_accounts("offline-aws-").await;
    assert_eq!(j.wait("SELECT count(*) FROM coding_artifacts", 2).await, 2);
    j.restart().await;
    let rows = sqlx::query(
        "SELECT project_id,plan_id,version,task_id,attempt_id,epoch FROM task_attempts",
    )
    .fetch_all(&j.store.pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        let lease = crate::offline::lease(row).unwrap();
        j.store
            .fence_attempt(
                &crate::admission::FenceRequest {
                    request_id: crate::RequestId::new(format!(
                        "fence-{}",
                        lease.task.task_id.as_str()
                    ))
                    .unwrap(),
                    lease,
                    actor: crate::PrincipalId::new("offline-project-owner").unwrap(),
                    evidence: crate::finance::EvidenceRef::new("offline-fence").unwrap(),
                },
                &FenceOnly,
                &crate::admission::SystemClock,
            )
            .await
            .unwrap();
    }
    // Several driver rounds.
    tokio::time::sleep(Duration::from_millis(3000)).await;
    j.expect(&[
        (
            "SELECT count(*) FROM attempt_states WHERE state='fenced'",
            2,
        ),
        (
            "SELECT count(*) FROM provider_capacity_reservations WHERE state='held'",
            2,
        ),
        (
            "SELECT count(*) FROM financial_events WHERE kind='reconcile'",
            0,
        ),
    ])
    .await;
    let finance = j.store.financial_snapshot(&j.project).await.unwrap();
    assert_eq!(finance.held.total().unwrap().minor_units(), 14);
    assert_eq!(finance.uncertain_liabilities, 0);
    j.finish().await;
}

/// RC-04 PR 3c: the received results are verified by a separate process with its
/// own launch, role and secret, accepted by the kernel, and published.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_installed_coding_work_is_independently_verified_accepted_and_published() {
    use crate::orchestration::coding::execution::{AuthenticatedReport, VerifierExecution};
    let mut j = Journey::start().await;
    j.consent_git().await;
    j.provider().await;
    j.plan().await;
    j.consent_accounts("offline-").await;
    assert_eq!(
        j.wait("SELECT count(*) FROM task_acceptances", 4).await,
        4,
        "two coding leaves, their group and the dependent leaf"
    );
    let created = "SELECT count(*) FROM git_publication_events WHERE kind='pr_created'";
    assert_eq!(j.wait(created, 2).await, 2);
    j.expect(&[
        ("SELECT count(*) FROM task_attempts", 4),
        ("SELECT count(*) FROM coding_verifier_executions", 2),
        ("SELECT count(*) FROM coding_verifier_reports", 2),
        ("SELECT count(*) FROM coding_verifications", 2),
        ("SELECT count(*) FROM coding_decisions", 2),
        (
            "SELECT count(*) FROM aws_launch_requests WHERE purpose='verifier'",
            2,
        ),
        (
            "SELECT count(*) FROM aws_execution_events WHERE purpose='verifier' AND kind='receipt'",
            2,
        ),
        // Every launch has its own role and secret.
        (
            "SELECT count(DISTINCT json_extract(record,'$.workload.task_role')) FROM aws_launch_requests",
            6,
        ),
        (
            "SELECT count(DISTINCT json_extract(record,'$.bootstrap.secret')) FROM aws_launch_requests",
            6,
        ),
        // A verifier holds no worker credential.
        ("SELECT count(*) FROM worker_credentials", 4),
        ("SELECT count(*) FROM git_publications", 2),
        (
            "SELECT count(*) FROM git_publications WHERE target_ref LIKE 'refs/heads/rolvya/%'",
            2,
        ),
        (
            "SELECT count(*) FROM git_publication_events WHERE kind='published'",
            2,
        ),
        (
            "SELECT count(*) FROM git_publication_events WHERE kind IN ('unknown','blocked','pr_unknown')",
            0,
        ),
    ])
    .await;
    let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT e.body,r.envelope FROM coding_verifier_executions e JOIN coding_verifier_reports r USING(execution_id) ORDER BY execution_id",
    )
    .fetch_all(&j.store.pool)
    .await
    .unwrap();
    let mut outputs = Vec::new();
    for (grant, envelope) in rows {
        let grant: VerifierExecution = serde_json::from_slice(&grant).unwrap();
        let envelope: AuthenticatedReport = serde_json::from_slice(&envelope).unwrap();
        assert_eq!(grant.authority, "offline-fargate-verifier-v1");
        assert!(
            grant
                .subject
                .starts_with("arn:aws:ecs:offline-region-1:000000000000:task/")
        );
        assert_eq!(envelope.report.verifier, grant.subject);
        outputs.push(envelope.report.outputs[0].content.clone());
    }
    outputs.sort();
    // Worker and verifier share one reservation and one invoice of 3; the
    // read-only leaf's failed attempt and its retry are 2 each.
    j.settled(4, 10).await;
    // The journaled authority is re-read: the exact grant is current only inside
    // its inspection window, under current Owner consent to the verifier account.
    let op = HostOperator::open(j.config.clone()).await.unwrap();
    let key = op.bootstrap.load_existing().await.unwrap();
    let mut grants = Vec::new();
    let bodies: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT body FROM coding_verifier_executions ORDER BY execution_id")
            .fetch_all(&j.store.pool)
            .await
            .unwrap();
    for body in bodies {
        grants.push(serde_json::from_slice::<VerifierExecution>(&body).unwrap());
    }
    let grant = grants.remove(0);
    let observed: i64 = sqlx::query_scalar("SELECT e.recorded_at FROM aws_execution_events e JOIN aws_sdk_receipts s USING(project_id,attempt_id,purpose,revision) WHERE e.attempt_id=? AND e.purpose='verifier' ORDER BY e.revision DESC LIMIT 1")
        .bind(grant.binding.attempt_id.as_str())
        .fetch_one(&j.store.pool)
        .await
        .unwrap();
    let current = |g: VerifierExecution, at: i64, historical: bool| {
        let (pool, key) = (j.store.pool.clone(), &key);
        async move {
            let mut tx = pool.begin().await.unwrap();
            before_stop(&mut tx, &g).await;
            crate::controller_keys::worker_auth::aws_fargate::execution::verifier::grant_in(
                &mut tx, key, &g, at, historical,
            )
            .await
        }
    };
    // Once its task is journaled as stopped, the grant is history only.
    {
        let mut tx = j.store.pool.begin().await.unwrap();
        assert!(
            crate::controller_keys::worker_auth::aws_fargate::execution::verifier::grant_in(
                &mut tx, &key, &grant, observed, false,
            )
            .await
            .is_err()
        );
    }
    assert_eq!(current(grant.clone(), observed, false).await, Ok(()));
    assert!(current(grant.clone(), observed + 15, false).await.is_err());
    for change in [
        |g: &mut VerifierExecution| g.authority = "aws-fargate-verifier-v1".into(),
        |g: &mut VerifierExecution| g.subject.push('0'),
        |g: &mut VerifierExecution| g.resulting_tree = g.artifact.clone(),
        |g: &mut VerifierExecution| g.fargate = None,
    ] {
        let mut g = grant.clone();
        change(&mut g);
        assert!(current(g, observed, true).await.is_err());
    }
    // A journaled request outside the exact simulated scope is never offline.
    let record: String = sqlx::query_scalar(
        "SELECT record FROM aws_launch_requests WHERE attempt_id=? AND purpose='verifier'",
    )
    .bind(grant.binding.attempt_id.as_str())
    .fetch_one(&j.store.pool)
    .await
    .unwrap();
    let scope = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(&record).unwrap();
        change(&mut v);
        crate::controller_keys::worker_auth::aws_fargate::execution::offline::simulated(
            &serde_json::from_value(v).unwrap(),
        )
    };
    assert!(scope(&|_| {}).is_ok());
    assert!(scope(&|v| v["account_ref"] = "offline-aws-task-a".into()).is_err());
    // A verifier account without a verifier, as a worker launch would be.
    assert!(
        scope(&|v| {
            v.as_object_mut().unwrap().remove("verifier");
        })
        .is_err()
    );
    assert!(scope(&|v| v["workload"]["memory_mib"] = 4096.into()).is_err());
    assert!(
        scope(&|v| {
            v["bootstrap"]["secret"] =
                "arn:aws:secretsmanager:offline-region-1:000000000000:secret:offline/other-AbCdEf"
                    .into()
        })
        .is_err()
    );
    let mut revoked = j
        .accounts
        .iter()
        .find(|a| {
            a.account_ref.as_str()
                == format!("offline-verifier-{}", grant.binding.task.task_id.as_str())
        })
        .unwrap()
        .clone();
    revoked.request_id = crate::RequestId::new("revoke-verifier").unwrap();
    revoked.expected_version = 1;
    revoked.revoked = true;
    j.consent_account(revoked).await;
    let mut tx = j.store.pool.begin().await.unwrap();
    before_stop(&mut tx, &grant).await;
    for (historical, accepted) in [(false, false), (true, true)] {
        let result =
            crate::controller_keys::worker_auth::aws_fargate::execution::verifier::grant_in(
                &mut tx, &key, &grant, observed, historical,
            )
            .await;
        assert_eq!(result.is_ok(), accepted, "historical={historical}");
    }
    drop(tx);
    // Owner revocation of a verified provider ends planner use of its credential.
    let registry =
        crate::controller_keys::provider_accounts::ProviderRegistry::open_offline(&op.bootstrap)
            .await
            .unwrap();
    let broker = crate::controller_keys::secret_broker::SecretBroker::open_offline(&op.bootstrap)
        .await
        .unwrap();
    assert!(broker.planner_current(&registry, &j.project).await.is_ok());
    let version = j.count("SELECT version FROM provider_connections").await;
    j.change_provider(serde_json::json!({"operation":"revoke","connection":"offline-connection","expected_version":version}))
        .await;
    assert!(broker.planner_current(&registry, &j.project).await.is_err());
    op.close().await;
    // Real output of the pinned command over the materialized result.
    assert_eq!(
        outputs,
        [
            "ROLVYA_COMPLETED_TEST task-a-test\n",
            "ROLVYA_COMPLETED_TEST task-b-test\n"
        ]
    );
    j.finish().await;
}

/// Inside a transaction that is never committed: the journal as it was before the
/// verifier's stop was observed.
async fn before_stop(
    c: &mut sqlx::SqliteConnection,
    g: &crate::orchestration::coding::execution::VerifierExecution,
) {
    sqlx::query("DROP TRIGGER aws_execution_events_delete")
        .execute(&mut *c)
        .await
        .unwrap();
    let removed = sqlx::query("DELETE FROM aws_execution_events WHERE attempt_id=? AND purpose='verifier' AND revision>(SELECT max(revision) FROM aws_sdk_receipts WHERE attempt_id=? AND purpose='verifier')")
        .bind(g.binding.attempt_id.as_str())
        .bind(g.binding.attempt_id.as_str())
        .execute(c)
        .await
        .unwrap()
        .rows_affected();
    assert_eq!(removed, 1, "exactly the stop observation");
}

/// RC-04 PR 4: a hold recorded while the model answers discards the answer, and
/// under the hold the credential is not used at all.
async fn planner_authority_is_current_before_and_after_the_call(j: &Journey) {
    use crate::{
        controller_keys::{provider_accounts::ProviderRegistry, secret_broker::SecretBroker},
        offline::{OfflineGit, OfflinePlanner},
        orchestration::planning::{PlanningAuthority, PlanningError, PlanningRequest},
    };
    use rolvya_domain::{
        ids::{PlanId, PlanVersion},
        plan::PlanKey,
    };
    use std::sync::Arc;
    let op = HostOperator::open(j.config.clone()).await.unwrap();
    let registry = Arc::new(ProviderRegistry::open_offline(&op.bootstrap).await.unwrap());
    let git = Arc::new(
        OfflineGit::open(&op.bootstrap, registry.clone(), op.store.clone())
            .await
            .unwrap(),
    );
    let broker = SecretBroker::open_offline(&op.bootstrap).await.unwrap();
    let planner = OfflinePlanner::new(git, registry, broker);
    let key = PlanKey {
        project_id: j.project.clone(),
        plan_id: PlanId::new("main").unwrap(),
        version: PlanVersion::new(2).unwrap(),
    };
    let request = PlanningRequest::new(key, "Offline-validation goal").unwrap();
    planner.produce(&request).await.unwrap();
    let database = j.config.database.clone();
    planner.fixture_during_call(Box::new(move || {
        let database = database.clone();
        std::thread::spawn(move || {
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                let store = crate::PlanStore::open(&database).await.unwrap();
                sqlx::query("INSERT INTO controller_restore_holds VALUES(?,?,?,?)")
                    .bind(random_id().unwrap())
                    .bind(random_id().unwrap())
                    .bind(random_id().unwrap())
                    .bind(crate::finance::now().unwrap())
                    .execute(&store.pool)
                    .await
                    .unwrap();
                store.pool.close().await;
            });
        })
        .join()
        .unwrap();
    }));
    let uses = "SELECT count(*) FROM secret_events WHERE request_id LIKE 'planner-%'";
    let before = j.count(uses).await;
    assert_eq!(
        planner.produce(&request).await,
        Err(PlanningError::Unavailable)
    );
    assert_eq!(j.count(uses).await, before + 1, "used, then discarded");
    assert_eq!(
        planner.produce(&request).await,
        Err(PlanningError::Unavailable)
    );
    assert_eq!(j.count(uses).await, before + 1, "not used under the hold");
    op.close().await;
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
