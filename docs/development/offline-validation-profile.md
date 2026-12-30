---
status: PR 1 merged (#68, corrected by #69); PR 2a merged (#70); PR 2b merged (#71); PR 3a merged (#72); PR 3b merged (#73); PR 3c merged (#75); PR 4 merged (#76); PR 5 merged (#77); RC-05 merged (#79; retry and installed acceptance)
issue: https://github.com/ygtdmr/rolvya/issues/48
---

# Offline-validation profile (RC-04)

RC-04 lets the installed controller run the complete journey with **no paid, live or networked dependency**, so that RC-05 can accept the installed system end to end. This page records the Owner-selected design (2026-11-29), the PR plan and what PR 1 implemented.

## Owner-selected design

1. **A separate Cargo feature and binary.** The `offline-validation` feature exists only in `rolvya-persistence-sqlite` and a separate `rolvya-controller-offline` binary (`required-features = ["offline-validation"]`).
   - The packaged production `rolvya-controller` is built without the feature, so it contains no offline authority code. No configuration value can enable it.
   - This keeps the RC-02 rule that no configuration switch enables execution.
2. **Four vertical PRs:**

| PR | Scope | Closes criterion |
| --- | --- | --- |
| 1 | Feature and binary; offline-only host configuration that production validation rejects (and the offline binary rejects production configuration); offline planner, runtime authority and entitlement verifier; a real Owner provider connection (Broker `create_connection`/`put_secret` → `prepare_provider_connection` Enroll/Grant → exact action → `verify_provider_account`) through the real registry, ledger, holds and admission | profile rejected by production validation; first task admitted (moved from #47); budget admission/holds identical to production |
| 2 | Offline Fargate simulator inside the installed service, honoring identity/bootstrap/lifecycle contracts (nonce + task identity binding, lease epoch) | — |
| 3 | Independent verifier and Git publisher against private local Git protocol fixtures | — |
| 4 | No-egress container run of the offline binary; model-backed main planner behind `PlanningAuthority` in the offline profile only | no network egress; model-backed planner |

## Credential intake (Owner-delegated choice, 2026-11-29)

Before RC-04 there was no path at all, in any binary, for an installed Owner to register a provider connection. The library flows existed: Broker `create_connection`/`put_secret`, `prepare_provider_connection` and `verify_provider_account`. But no HTTP route or host command reached them.

Chosen: **host intake, browser consent.**
- The operator supplies the credential on the controller host through stdin to a host command. The secret never transits a browser.
- The Owner then approves the exact connection change (Enroll/Grant) through the existing `ProviderConnection` exact-action ceremony in the panel.
- Verification runs through the installed `EntitlementVerifier`: `Unavailable` in production, the offline verifier in the offline binary.

The rejected alternative was browser credential entry. It would widen the ADR 0044/0045 Secret Broker boundary to the browser.

Second finding: the Broker's admin authority (`HumanAuthority`) is `Unimplemented` in production, so no binary can store a secret today. A production intake authority is part of the open P0 Broker work (OQ-005) and is **not** added by RC-04. The offline binary supplies a feature-gated intake authority that accepts only `offline-` connection scopes submitted by the host operator, plus the simulated AWS controller record (PR 2b) and the simulated GitHub App key and webhook secret (PR 3a). The production binary keeps `Unimplemented`.

## Invariants

- **Production stays closed.** The production binary still composes only `ClosedRuntime`, `ClosedPlanning` and the `Unavailable` entitlement verifier and reconciliation authority. `billable_execution_allowed` stays `false` in both binaries.
- **Two-way refusal.** The production build cannot parse the offline marker, and `ControllerService::prepare` refuses it in any build. The offline binary and `prepare_offline` refuse a configuration without the marker; a marked configuration must use a loopback origin and listener, with no email or support URL. `serve` in the offline binary prints an `offline_validation_profile` event. There is no offline readiness field, and certificate file paths are not inspected for public PKI.
- **No authority shortcuts.** Offline authorities replace only what is external: model provider, entitlement evidence, worker infrastructure and Git remote. Every human, budget, plan, admission, fencing and acceptance decision runs through the same code as production. Fixture-only direct row inserts (for example the test `fixture_registry`) are not used by the profile.
- **Offline identities are unmistakable.** Every offline model provider, account, deployment and integration identifier starts with `offline-`, and the offline verifier accepts nothing else. The AWS simulator is the exception, because production code fixes the provider name `aws`/`aws-ecs-fargate` and a 12-digit account: it uses the unassignable account `000000000000` in the nonexistent region `offline-region-1`, its access keys start with `offline-`, and the intake accepts exactly that one scope. The GitHub simulator is the second exception: the provider name `github` and its purposes are fixed, while its connection, account and records start with `offline-`. Production has no explicit check on the prefix: it has no verifier that attests any identity, and it cannot deserialize `EvidenceSource::Offline`.
- **Spend:** zero by construction. No offline provider or AWS adapter has a network client. The only sockets are the loopback human and worker HTTPS listeners and the simulated task's client to the latter.

## PR 2 split (Owner-selected, 2026-11-29)

The offline simulator will run the **real** `FargateExecution` journal, bootstrap and possession code; only the external AWS endpoints become a network-free simulator, behind narrow `offline-validation` seams (PR 2b). PR 2a prepares that without opening any gate.

**PR 2a (merged, #70):**
- `RuntimeAuthority` returns a `ProjectExecution { authority, adapter }`, and the supervisor dispatches through that `LaunchAdapter`. `ClosedRuntime` uses the uninhabited `NoAuthority` for both. At PR 2a the offline runtime still used `SyntheticProvider`; PR 2b replaced it.
- Owner consent to an AWS account enrollment, in both binaries: `POST …/connections/aws/account/prepare` (`{enrollment, confirm}`), then the shared fresh-proof ceremony at `…/connections/aws/account` (`PanelActionKind::AwsInfrastructure`). Consent alone creates no account, credential use or launch request. The enrollment references an existing Broker credential and carries no secret.
- `GET …/connections/aws/account/{action}` and `GET …/connections/provider/{action}` read a recorded outcome after a lost acknowledgement. The provider route was missing from PR 1.

**Still closed in production:** `FargateExecution::activation` (`LiveLaunchDisabled`), the ECS mutating transport, `RestrictedDistribution`, `ProofOrigin`, qualification and AWS launch. Outside tests and the offline build nothing constructs `FargateExecution` or the worker HTTPS listener.

Evidence: `resilience::runtime::supervisor_drives_activated_plan_…` counts launches through the supplied adapter (fails if the supervisor ignores it). `browser_aws_account_consent_is_owner_only_exact_and_enrolls_nothing` covers the HTTPS ceremony and refusals (fails if the action-kind check is removed).

## PR 2b: offline Fargate journey

`prepare_offline` now runs an activated plan to acceptance: `rolvya-controller-offline offline-aws-intake` → Owner consent → controller check and enrollment → admission → launch journal → receipt binding → protected bootstrap → possession proof over the worker HTTPS listener → worker messages → leaf acceptance and group aggregation.

| Piece | Location |
| --- | --- |
| AWS simulator (ECS, STS, Secrets Manager wire protocol, in process) | `worker_auth/aws_fargate/offline.rs`: `OfflineAws`, `OfflineDistribution` |
| Seam of the real journal | `aws_fargate/execution/offline.rs`: activation for the exact simulated workload, ECS transport, simulated qualification issuer |
| Adapter, worker listener and lifecycle driver | `worker_auth/offline.rs`: `OfflineFargate` (a `LaunchAdapter`), `OfflineFleet` |
| Policy of the shared worker boundary | `offline.rs`: `OfflineWorkerPolicy`; it rechecks dispatches and cannot admit, validate or fence |
| Host intake | `operations/offline.rs::offline_aws_intake`; the simulated credential is generated on the host, so an operator cannot supply a real AWS key |

Every seam is compiled only for `offline-validation` (or existing tests). What is real and what is simulated:

| Concern | Offline run |
| --- | --- |
| Owner consent, Broker encryption and scoped credential use, controller check, enrollment, MACs | production code |
| Budget, entitlement, capacity, lease, fencing, launch journal, receipts | production code |
| AWS SDK serialization, SigV4 signing, response decoding and correlation | production code |
| Bootstrap encryption, challenge state, possession HMAC, TLS exporter binding, worker credentials | production code |
| AWS endpoints, task-role exclusivity (`DeliveryVerification`), `activation` | simulated |
| Qualification evidence | simulated `Simulated`-level statements signed by a per-process key, checked by the production operation gate (including restore hold and financial state) |
| Worker process | in-process client with only its role's secret and a TLS endpoint; the script's idle waits are skipped |

Design consequences:
- **One AWS enrollment per task.** `aws_launch_requests.task_role` and the bootstrap secret are unique by schema, so an enrollment serves a single attempt. The intake returned three enrollments at that point, and each needs its own Owner ceremony. A retry of the same task had no infrastructure until RC-05.
- **No consent, no admission.** A project task is admitted only while its account is consented and enrolled.
- **The loop does not play the worker.** The offline pass uses `events: 0`; results arrive only over HTTPS.
- Production builds cannot parse records with the offline origins (`ProofOrigin::OfflineSimulation`, `Origin::OfflineSimulation`, qualification `simulation`).

Two defects of PR 1 were found by the longer journey and fixed here:
- The offline policy expected validator `offline-validator`, while the acceptance kernel always uses `synthetic-validator`. The offline profile could admit tasks but could never accept one.
- The permit expiry was derived from the current second twice. When a second boundary fell between the two derivations, the attempt stayed in `Conflict`. It is now the enrollment's expiry.

Limitations:
- Simulator state is in memory. After a controller restart its tasks are missing, the attempt is fenced by its lease and, because its retry needs that task's final invoice, the task does not finish. Restart recovery of the AWS journal stays covered by the existing crash tests, not by this journey.
- The driver does not stop tasks or request cleanup, and no cost evidence existed until PR 5, so all holds remained.
- The worker listener is offline-only, on an ephemeral loopback port. A production worker listener address, certificate and lifecycle driver are not designed here.
- The journey ran in process at PR 2b; PR 4 runs the installed offline binary, also without network.

Evidence: `operations::tests::offline::offline_installed_journey_runs_the_plan_through_the_real_fargate_journal` (no admission without provider verification, none without AWS consent; then 3 launches, receipts, bindings, consumed possession proofs and worker credentials, 4 acceptances, and all holds retained) and `aws_fargate::offline::tests` (real-looking keys, unregistered or altered launches, other roles, other workloads and value-before-policy are refused).

Mutation checks: each of these changes fails a test — letting the loop deliver worker events, ignoring account readiness, accepting any task role for a secret read, accepting any access key, and accepting any workload as simulated.

## PR 3 split (Owner-selected, 2026-11-29)

Reality check before PR 3: the installed service cannot run a coding task at all. The control loop accepts only `ReadOnly` leaves, the worker listener holds one plan's coordinator, the Git repository consent had no REST path, and the verifier and GitHub client are closed. Owner decisions:

- **Three PRs.** 3a: Git repository consent, host intake and the GitHub simulator. 3b: coding admission in the control loop, source pinning and worker code delivery. 3c: independent verifier, acceptance and publication, end to end.
- **The verifier runs in a separate offline process**, keeping the rule that verification commands are never executed by the controller. It is the same host and user, so it is not sandbox evidence; the real isolation gate stays closed.
- **Coding admission is shared code, closed by authority.** The coordinator admits a coding task only if the `RuntimeAuthority` explicitly grants it. `ClosedRuntime` never does.

**PR 3a (merged, #72):**

| Piece | Location |
| --- | --- |
| Owner consent to a repository binding, both binaries | `POST …/connections/github/repository/prepare` (`{binding, confirm}`), the shared ceremony at `…/connections/github/repository` (`PanelActionKind::GitRepository`), `GET …/connections/github/repository/{action}` |
| GitHub simulator (REST, in process, no socket) | `github_app/offline.rs`: `OfflineGitHub`, `GitHubRemote::open_offline` and `offline_register` |
| Host intake | `offline-git-intake` on stdin: base64 PKCS#8 RSA key (at least 2048 bits); the webhook secret is generated. Never supply a real App key |

Real in an offline run: Owner consent, Broker custody and key use, App JWT signing, token validation, object identity checks, pinned reads and the publication journal. Simulated: the remote. It checks the JWT signature and times, grants only scoped one-repository tokens, requires valid objects, accepts only new refs under `refs/heads/rolvya/` and opens only draft pull requests.

Consent contacts no remote. Production keeps `LiveIntegrationDisabled`, and the production Broker intake is `Unimplemented`, so no production binding can reference a stored key.

Limitations: at PR 3a the service did not use the publisher (3b reads through it; publication is 3c). Simulator state is in memory, so after a restart a published ref reads as missing, the journal reports `Unknown`, and it does not write again. No panel UI. Webhook delivery is not simulated.

Evidence: `browser_git_repository_consent_is_owner_only_exact_and_contacts_no_remote` shares the AWS consent test's ceremony and refusals. The installed journey adds consent over HTTPS, a pinned read, publication of an accepted synthetic artifact, idempotent replay, a draft pull request, an unchanged source branch, refusal outside the consented prefix, and production refusal. `github_app::offline::tests` cover JWT, token scope and expiry, and protected refs.

Mutation checks: each of these changes fails a test — allowing a protected ref, moving an existing ref, accepting an expired JWT, an expired token or an invalid JWT signature, ignoring the action kind, ignoring `confirm`, and storing an App key or webhook secret under the wrong purpose. The App key purpose mutant initially survived; its assertion was added.

**PR 3b (merged, #73):**

| Piece | Location |
| --- | --- |
| Explicit grant, shared code | `runtime::CodingExecution` in `ProjectExecution::coding`; `None` keeps coding leaves blocked. `ClosedRuntime` returns no execution, and the grant has no constructor in a production build |
| Admission in the pass, shared code | `SyntheticCoordinator::admits_coding` and `coding_admissible`: typed coding criterion, remote write scope, sealed pinned source, current Owner repository consent, no restore or recovery hold. Budget, entitlement and capacity admission are unchanged |
| Results in the pass, shared code | A received coding result is reported `VerificationUnavailable`; it never enters the synthetic predicate. No synthetic job is created for a coding leaf |
| Listener, offline build | `CodingPlans` opens the active plan's coordinator per project. It only routes; the server and coordinator re-check credential, lease and scope |
| Planning and pinning, offline build | `offline/git.rs`: with current Git consent `task-a` and `task-b` are coding leaves over the pinned source; without it the plan stays read-only; any other failure drafts nothing. Pinning uses the real publisher read |
| Simulated worker | `run_coding`: sealed work and source over HTTPS, one deterministic edit, an untrusted result. No model |

Attaching the coding key alone still admits nothing. The verification command in the context is data and is not executed by any part of PR 3b.

Limitations at 3b: no verification, acceptance or publication (3c), so a coding attempt ended `ResultReceived`, its lease later expired and, because an enrollment serves one attempt, it was not retried. The verifier listener route was not routed per project. Model calls are not exercised.

Evidence: `coding_pass_admission_requires_explicit_grant_pin_consent_and_no_hold` (shared kernel) and `offline_installed_coding_work_is_pinned_delivered_and_never_self_accepted` (installed service: pinning before admission, no admission without provider and AWS consent, two delivered results with exactly the planned edit, no verification, acceptance or publication, holds retained).

Mutation checks: 10 mutants are caught — implicit grant, missing admission precondition, ignored recovery hold, ignored consent version, repository or prefix, coding results sent to the synthetic predicate, synthetic jobs for coding leaves, a supervisor that drops the grant, and a planner that drafts nothing without consent. The consent-version mutant initially survived; its assertions were added.

**PR 3c (merged, #75):**

| Piece | Location |
| --- | --- |
| Verifier launch, offline build | `FargateExecution::offline_verifier`: the real verifier journal over the same boot record, with its own account, task role, execution role, task definition and secret. Its enrollment is `offline-verifier-<task>`, and it needs its own Owner consent |
| Executable pinning | The enrolled container command commits to the verification policy and to the measured hash of each command executable on this host (`/usr/bin/dash`). The controller reads that file and never runs it. A changed executable no longer matches the consented enrollment |
| Grant classification | `offline-fargate-verifier-v1`: re-read from the journal only in the offline build, only for the exact simulated account, workload and secret, and only under current Owner consent. A production build treats it as untrusted |
| Protected delivery | `OfflineDistribution::publish_verifier` over the shared `broker_publish_verifier`; `DeliveryVerification::check` accepts the simulated origin only in the offline build |
| Listener | `coding_for_execution` routes a verifier request to its project. It is not authority: the coordinator re-reads the sealed grant and verifies the signature and TLS channel binding |
| Separate process | `rolvya-controller-offline offline-verify`, standard input only: its role's payload, the delivery plan, the controller address and certificate. Cleared environment, private empty working directory, no configuration, database or key path. It rebuilds and re-derives everything over TLS, checks the launched command's hashes, runs the commands and submits one signed report |
| Acceptance | `SyntheticCoordinator::accept_coding_result` with `OfflineCodingValidator`, which can recheck a dispatch and validate as `coding-validator` only |
| Publication | `OfflineGit::publish`: the real journal, one new `refs/heads/rolvya/` ref and one draft pull request per accepted coding leaf. Nothing is merged |

Order for one received result: controller check of the verifier account, journaled launch, provider inspection, protected delivery, process, repeated inspection while it runs (each request needs one younger than 15 seconds), acceptance, publication. Worker and verifier exposure add up to the one admission reservation, so no second reservation exists.

Fail-closed behavior:
- Without the Owner's consent to the verifier account, the result stays untrusted.
- A verifier launch that fails after submission marks the exposure unknown, which is a financial risk for the whole project. No further launch or message is authorized.
- A verification or publication is tried at most three times by one controller process. A journaled launch is never repeated. After a restart the simulated task is missing, so the attempt is fenced by its lease and the task does not finish.
- A process exit status grants nothing. Acceptance reads the sealed, signed report.

Limitations:
- **Not sandbox evidence.** The process runs as the same operating-system user on the same host, so it could read files that user can read. Its commands run [without network and without access to other processes](coding-verifier.md#code-under-verification). In a production build launch, delivery and grants stay closed.
- If the service stops while a command runs, the verifier process is killed, but the command's own process group is not.
- The intake now returns five enrollments and needs `/usr/bin/dash`; without it the AWS intake is refused.
- Failure reasons are not reported per step; the service prints one generic line.
- The worker, model and repository are still simulated. No stop, cleanup or cost evidence existed until PR 5, and all holds remained.
- The installed tests run the process entry point from the test executable. The `offline-verify` command of the packaged offline binary is compiled and first ran end to end in PR 4.

Evidence: `offline_installed_coding_work_is_independently_verified_accepted_and_published` (installed service: five launches with five roles and five secrets, two signed reports with the real command output, four acceptances including the group and its dependent leaf, two refs and two draft pull requests, no unknown or blocked outcome, holds retained; a stale, altered or differently classified grant and a revoked verifier consent are refused). `offline_installed_coding_work_is_pinned_delivered_and_never_self_accepted` now shows that results stay untrusted without verifier consent. Unit tests cover verifier scope separation, the shared reservation, process input refusal and the bounded tries.

Mutation checks: 15 mutants are caught — a verifier grant without current consent, any grant authority, a request whose workload is not the simulated one, the worker's workload for a verifier, full worker exposure, no per-project route, an inherited environment, spending attempts while consent is missing, unbounded tries, no acceptance, the wrong validator, a missing verifier enrollment, a shared secret, a wrong executable hash, and an undeclared verifier workspace; the missing-consent wait and the workload mutants initially survived and their assertions were added. Three mutants survive because another check refuses the same case: the 15-second grant freshness (the delivery evidence expires at the same time), the process flag names (their hashes are checked), and a narrower pull request retry query (publication and pull request run in one call).

## PR 4: installed run without network, and model-backed planner

Owner decisions (2026-11-29): one PR; the model is a **simulated endpoint**; a project and its first ceiling come from an **offline-only host command**, and production's gap stays open.

| Piece | Location |
| --- | --- |
| Host intake | `offline-project-intake` on stdin (`{project, ceiling_minor}`): the project row and a simulated USD ceiling of at most 10,000 minor units, in one transaction. The ledger refuses a legacy ceiling after the first human enrollment, so the command runs before it. It is refused for an existing project, and the packaged binary has no such command |
| Planner contract | `offline/planner.rs`: a versioned request with the goal as data and the allowed task slots, and one strict JSON proposal |
| Controller-fixed content | Plan key, task identities and kinds, criteria, repository scope, resources and costs. The model proposes structure, text and a model and effort, which the assignment policy checks |
| Untrusted output | Unknown fields, slots or models, duplicates, oversized or control text, truncated answers and a reflected credential refuse the whole answer. No repair and no second call. The plan validator and the Owner's exact-action activation still decide |
| Credential | `SecretBroker::consume_planner`: the production connection, consent, credential and entitlement checks (`gate::entitled`, split from `eligible` without a behavior change), no restore hold, one audited use. The checks run again after the call |
| Simulator | `OfflineModel`: in process, no socket. It accepts only keys that start with `offline-`, so a real key is refused |
| Installed journey | `apps/controller/tests/offline_journey.rs`: the `rolvya-controller-offline` binary from empty disk to two draft pull requests, only through host commands and HTTPS, including the `offline-verify` process |
| Without network | `scripts/offline-container-journey.sh`: the same test binary in a pinned `ubuntu:24.04` image, `--network none`, non-root, read-only, no capabilities, 2 GiB. The test first requires that every route is loopback. CI runs it after the Rust checks |

A plan draft now needs the consented and verified provider, so that step moves before the draft. Without it the draft is refused and the credential is not used.

Limitations:
- **No evidence about a real model.** The simulator answers with a fixed shape.
- **Planning has no ledger entry.** The simulated call is free. How a paid planning call is bounded and reserved before any attempt exists is undecided and needs an Owner decision before production.
- The container shares the host kernel and runs a debug build. The packaged release layout, systemd unit and full acceptance report are RC-05.
- Container routes are checked, not the binary's every possible call. Any external connection would fail in that run.
- The panel still has no provider, AWS or Git consent UI, and production still has no initial budget path.

Evidence: `installed_offline_binary_runs_from_empty_disk_to_simulated_pull_requests` (build host, and without network; with a network the same container run fails its route check), `offline::planner::tests`, and the installed in-process journeys, which add: no draft without a verified provider, one audited key use per draft, an answer discarded when a restore hold appears during the call, no key use under that hold, none after the Owner revokes the provider, and the intake refusals.

Mutation checks: 14 of 14 are caught — ignoring the restore hold, the entitlement or the second check, any simulator key, a reflected credential, duplicate tasks, another kind, unchecked text, dependent coding work, a truncated answer, an unchecked model choice, an unaudited use, an unbounded ceiling, and a production configuration. The hold, entitlement and second-check mutants initially survived, and their tests were added.

## PR 5: simulated financial reconciliation

Owner decisions (2026-11-29): offline-only reconciliation may close simulated holds, and a simulated invoice is **smaller than its hold**, so that both the settled and the released path run. Every amount is invented; no real charge or credential exists.

| Step | Code |
| --- | --- |
| Ended attempt | Only `succeeded` or `fenced`. An unaccepted attempt keeps its hold, even when its worker has stopped |
| Stop evidence | `FargateExecution::reconcile` journals a provider inspection for the worker and, if launched, the verifier. The driver asks only about tasks that the simulator still knows and reports stopped |
| Launch end | `OutboxDispatcher::reconcile` moves the dispatch to `finished` |
| Invoice | `offline/billing.rs`: one unit for the model account and one per stopped task, over exactly the journaled tasks; its digest is the billing evidence |
| Ledger | `billing::settle` → `FinancialCommand::Reconcile` (`Final`) in one transaction that also requires no restore hold, an ended and finished attempt, and a certain liability. Its authorization permits that one exact request |
| Capacity | `ProviderRegistry::reconcile_capacity` with `OfflineReconciliation`; the kernel again requires an ended attempt, a finished launch and a final, certain, empty liability |

An invoice is 3 for a verified coding attempt and 2 for a read-only one, against a hold of 7.

Fail-closed behavior: a running, unknown or uncertain execution, a restore hold, a missing task or a foreign statement leaves the hold and the capacity in place. A final liability is never settled again. After a controller restart the simulator knows no task, so unsettled attempts keep their holds.

The production registry keeps `Unavailable`, the production controller has no billing evidence source, and there is no migration.

Limitations: invoices arrive at once and match the estimate; late, disputed, partial or larger invoices are covered by the existing ledger tests, not by this journey. The invoice is not signed by a separate party. There is no cleanup of simulated secrets and no refund.

Evidence: the installed journeys (in process, as the installed binary, and without network) end with every hold settled and released; `offline_settlement_needs_ended_finished_certain_attempt_and_no_hold` refuses an admitted, active, uncertain or held state, a second invoice and a foreign statement; `offline_settlement_without_provider_evidence_keeps_every_hold` restarts the service and fences two attempts, whose holds stay without invented uncertainty.

Mutation checks: 10 of 11 are caught — ignoring the restore hold, an admitted attempt, an active launch, uncertainty or finality, accepting any statement or an invoice without tasks, billing a task that the simulator does not report stopped, leaving out the verifier, and listing admitted attempts. Three of them initially survived and their tests were added. The survivor drops the driver's check of the journaled stop; the simulator state and, for the worker, the dispatch state refuse the same case.

## RC-05: consented retry and installed acceptance

Owner decisions: a retry uses a **second AWS enrollment, consented in advance**; without that consent there is no retry. Acceptance runs on an **optimized offline binary of the same commit**, which is not distributed. One pull request, no migration.

| Step | Code |
| --- | --- |
| Failure | The first simulated worker of `task-c` always fails with `FailureClass::Transient` (`offline::behavior`, fixed by task and attempt ordinal) |
| Recovery | Unchanged kernel: the attempt is fenced, its stopped task is observed, its invoice settled and its capacity released, and `reconcile_fenced` records the earliest retry time |
| Infrastructure | `Purpose::Retry`: its own account reference `offline-retry-task-c`, task role, secret and task definition. The launch uses the account that admission reserved |
| Consent | `offline-aws-intake` returns six enrollments (three tasks, one retry, two verifiers). Attempt 2 is admitted only with current consent to the retry's enrollment; there is no attempt 3 |

Only `task-c` has a retry enrollment. The kernel classifies failures of synthetic read-only leaves only and never retries a coding leaf, so a second enrollment for `task-a` or `task-b` would be unused authority. The retry uses the same model and worker.

`apps/release/src/journey.rs` is the single installed journey. The test build runs it (`offline_journey`), and `rolvya-release installed-journey` runs it on the optimized binary; see [release candidate validation](release-candidate-validation.md#installed-acceptance-and-release-decisions).

Evidence: `offline_installed_journey_runs_the_plan_through_the_real_fargate_journal` waits past the recorded retry time without consent and sees no second attempt, then consents and sees exactly one, with its own role and secret, after that time, and every hold settled. `only_the_retried_task_has_a_retry_scope_and_it_is_its_own` covers the scope.

Mutation checks: 11 of 11 are caught — the first account for the retry, no consent, no fault, a retry enrollment for every task, a shared role or secret, a verifier account without a verifier, a third attempt, a writable root, an unchecked memory limit, and a sealed journey pass. The verifier-account and third-attempt mutants initially survived and their tests were added; a third survivor exposed a redundant check, which was removed.

## PR 1 implementation

| Piece | Location |
| --- | --- |
| Feature and binary | `offline-validation` in `rolvya-persistence-sqlite` and `apps/controller`; `rolvya-controller-offline` (`src/bin/offline.rs`, `required-features`); shared CLI `apps/controller/src/cli.rs` with `Profile` |
| Configuration marker | `DeploymentConfig::offline_validation` exists only in the offline build (`deny_unknown_fields` makes the production parser refuse it); `is_offline_validation()`; offline runs require a `localhost`/`127.0.0.1` origin, a loopback listener, and no email or support URL |
| Two-way refusal | Each CLI entry refuses the other profile's configuration; `ControllerService::prepare` and `prepare_offline` each refuse the other profile with the exact `InvalidConfiguration` error (test); release installed-prefix stages run the **packaged** binary on one loopback configuration, accepted without the marker (`offline-refusal-control-accepted`) and refused with it (`offline-profile-refused-by-production`) |
| Offline authorities | `crate::offline`: `OfflinePlanner`, `OfflineAuthority` (per-project scheduler principal; production registry), `OfflineRuntime`. RC-02's `RuntimeAuthority::for_project` now receives the project's recorded scheduler principal (`projects.owner_actor`, read by the supervisor) and returns `Arc<Authority>` |
| Entitlement | `provider_accounts::offline::OfflineVerifier` (`EvidenceSource::Offline`, exists only with the feature) attests only all-`offline-` API-key identities with an Owner; `ProviderRegistry::open_offline` |
| Credential intake | `secret_broker::offline`: intake authority accepting only `offline-host-operator` connection creation and first store of `offline-` scopes; host command `rolvya-controller-offline offline-provider-intake <config>` (stdin) returns the exact `ConnectionDraft` |
| Owner consent (both binaries) | `POST …/connections/provider/prepare` (`{change, confirm}`), the shared ceremony at `…/connections/provider` (`PanelActionKind::ProviderConnection`), `POST …/connections/provider/verify`. Production installs no registry on the server, so verification is unavailable there |
| Composition | `ControllerService::prepare_offline`: loopback TLS without WebPKI trust (`ServerIdentity::offline`), offline planner, offline runtime over the offline-verifier registry; persistent-storage qualification not required |

Evidence: `operations::tests::offline::offline_profile_admits_first_task_through_verified_provider_connection` (extended and renamed by PR 2b) ran the real `prepare_offline` composition over HTTPS:
- login, binding, offline planner draft and exact-action activation;
- **no admission** while the plan is active and a budget exists but no provider is verified;
- host intake, Owner consent ceremony and offline verification;
- the RC-02 loop then **admits the first task**, with a provider capacity reservation and ledger events.

The test also asserts that the production `prepare` refuses the offline configuration.

Correction to #68: as merged, `prepare` had no such check. Its test asserted only `is_err`, which the fixture's untrusted certificate already caused (`Unauthorized`). The release stage likewise had no positive control, and this page claimed a readiness field and a production prefix check that did not exist. The follow-up adds the check, the exact-error assertions and the control, and corrects the text. The CLI entry check and the production parser's refusal were present in #68. Unit tests cover the loopback-only marker, the intake authority's refusals (other actors, scopes, CLI mode, purposes, and every non-intake Broker action) and the verifier's prefix and mode requirements.

Answered during PR 1: no G1-11 qualification evidence is needed for the synthetic provider path. Admission requires the registry entitlement, Owner consent, policy revision, capacity and ledger reservation, and those are exactly what the profile exercises. The packaged binary's exclusion of the feature is proven behaviorally by the installed-prefix stage; a symbol inspection is not added.

Remaining limitations of PR 1: the initial budget ceiling still has no browser path (the journey seeds pre-human legacy history); the panel has no provider-consent UI yet (REST only); there is still no host command to create a project row (the journey uses the store directly). These are RC-05 inputs.

## RC-09: offline mail and separated recovery drill

Owner-selected on 2026-12-03 for [#53](https://github.com/ygtdmr/rolvya/issues/53). Both parts exist only in the offline build; the production controller is unchanged.

| Piece | Location |
| --- | --- |
| Configuration | `DeploymentConfig::offline_email` (`operational_mail::OfflineMail`): an `SmtpConfiguration` plus a DER `ca_certificate`. The field exists only in the offline build and requires `offline_validation`. The host must be `localhost` and the port at least 1024. The credential, delivery key and certificate files follow the same path rules as production mail. The production `email` field stays refused in an offline run. |
| Trust | `OperationalEmail::offline` trusts only the configured certificate, not WebPKI. It is the offline qualification of this adapter; production `inspect` still never qualifies. |
| Composition | `prepare_offline` installs the adapter as the mail transport and delivery authority (`HumanBrowserServer::install_mail`); production installs neither. |
| Signed delivery | Host command `rolvya-controller-offline offline-record-mail-delivery <config>` reads a `SignedDelivery` on stdin and calls the existing `record_delivery`. It completes only an accepted dispatch and issues nothing. |
| Production refusal | The installed-prefix stage `offline-mail-refused-by-production` runs the packaged binary on a loopback configuration whose only difference from its accepted control is `offline_email`. |

The journey stage `email-sign-in-after-signed-offline-delivery` runs a loopback implicit-TLS SMTP receiver with its own certificate. It checks the SMTP credential, reads the operation, commitment and code from the one message, and confirms that the code is refused before the delivery statement exists. A statement signed by another key is refused. The statement signed by the configured delivery key is recorded with the host command, the code then signs the Owner in, and the same code is refused again. The first human is enrolled with password and verified email and with email sign-in enabled.

The journey stage `separated-recovery-drill-measured` takes a new backup, copies only that backup into one directory and the emergency kit into another, and checks that the recovery secret is not in the backup copy. It restores into empty data and key directories with `restore-db` and `recover-key`, and requires a loaded key, a verified restore, `external_reconciliation_required` and no billable execution. The report records the backup age when the restore began (`recoveryPointSeconds`) and the time from empty directories to the verified, held restore (`recoveryTimeMs`).

Evidence: `operations::tests::offline::offline_mail_is_loopback_only_and_needs_the_offline_marker` and the installed journey. Mutation checks: four configuration mutations (no marker check, any host, any port, no credential path check) fail the configuration test. With both delivery gates removed (the challenge `delivered` state and the signed delivery lookup), the journey fails at `email-sign-in-after-signed-offline-delivery`. With only one removed, the other still refuses the code, so the journey passes.

Limits: the receiver and the delivery signer are fixtures in the same harness, not an independent provider; no real mailbox, DNS, provider SMTP or deliverability is exercised. The drill directories are local; they are not off-host custody, and the backup key stays on the host. One drill is one measurement, not a recovery objective. Real off-host custody remains [#56](https://github.com/ygtdmr/rolvya/issues/56).
