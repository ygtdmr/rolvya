---
status: PR 1 implemented (feature/binary, refusal both ways, offline planner/runtime/verifier, host intake, Owner provider consent REST, first task admitted); PRs 2–4 pending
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

Second finding: the Broker's admin authority (`HumanAuthority`) is `Unimplemented` in production, so no binary can store a secret today. A production intake authority is part of the open P0 Broker work (OQ-005) and is **not** added by RC-04. The offline binary supplies a feature-gated intake authority that accepts only `offline-` connection scopes submitted by the host operator. The production binary keeps `Unimplemented`.

## Invariants

- **Production stays closed.** The production binary still composes only `ClosedRuntime`, `ClosedPlanning` and the `Unavailable` entitlement verifier and reconciliation authority. `billable_execution_allowed` stays `false` in both binaries.
- **Two-way refusal.** The production binary rejects any offline marker in its configuration. The offline binary refuses production markers: public PKI paths, an SMTP configuration, any real provider/AWS/GitHub endpoint, and any non-loopback listener. It also prints a non-suppressible `offline_validation` banner and readiness field.
- **No authority shortcuts.** Offline authorities replace only what is external: model provider, entitlement evidence, worker infrastructure and Git remote. Every human, budget, plan, admission, fencing and acceptance decision runs through the same code as production. Fixture-only direct row inserts (for example the test `fixture_registry`) are not used by the profile.
- **Offline identities are unmistakable.** Every offline provider, account, deployment and integration identifier starts with `offline-`. The offline verifier accepts nothing else, and production paths reject the prefix.
- **Spend:** zero by construction. No offline adapter has a network client.

## PR 1 implementation

| Piece | Location |
| --- | --- |
| Feature and binary | `offline-validation` in `rolvya-persistence-sqlite` and `apps/controller`; `rolvya-controller-offline` (`src/bin/offline.rs`, `required-features`); shared CLI `apps/controller/src/cli.rs` with `Profile` |
| Configuration marker | `DeploymentConfig::offline_validation` exists only in the offline build (`deny_unknown_fields` makes the production parser refuse it); `is_offline_validation()`; offline runs require a `localhost`/`127.0.0.1` origin, a loopback listener, and no email or support URL |
| Two-way refusal | Each CLI entry refuses the other profile's configuration; `ControllerService::prepare` refuses an offline configuration (test); release installed-prefix stage `offline-profile-refused-by-production` runs the **packaged** binary against a loopback offline configuration and requires failure |
| Offline authorities | `crate::offline`: `OfflinePlanner`, `OfflineAuthority` (per-project scheduler principal; production registry), `OfflineRuntime`. RC-02's `RuntimeAuthority::for_project` now receives the project's recorded scheduler principal (`projects.owner_actor`, read by the supervisor) and returns `Arc<Authority>` |
| Entitlement | `provider_accounts::offline::OfflineVerifier` (`EvidenceSource::Offline`, exists only with the feature) attests only all-`offline-` API-key identities with an Owner; `ProviderRegistry::open_offline` |
| Credential intake | `secret_broker::offline`: intake authority accepting only `offline-host-operator` connection creation and first store of `offline-` scopes; host command `rolvya-controller-offline offline-provider-intake <config>` (stdin) returns the exact `ConnectionDraft` |
| Owner consent (both binaries) | `POST …/connections/provider/prepare` (`{change, confirm}`), the shared ceremony at `…/connections/provider` (`PanelActionKind::ProviderConnection`), `POST …/connections/provider/verify`. Production installs no registry on the server, so verification is unavailable there |
| Composition | `ControllerService::prepare_offline`: loopback TLS without WebPKI trust (`ServerIdentity::offline`), offline planner, offline runtime over the offline-verifier registry; persistent-storage qualification not required |

Evidence: `operations::tests::offline::offline_profile_admits_first_task_through_verified_provider_connection` runs the real `prepare_offline` composition over HTTPS:
- login, binding, offline planner draft and exact-action activation;
- **no admission** while the plan is active and a budget exists but no provider is verified;
- host intake, Owner consent ceremony and offline verification;
- the RC-02 loop then **admits the first task**, with a provider capacity reservation and ledger events.

The test also asserts that the production `prepare` refuses the offline configuration. Unit tests cover the loopback-only marker, the intake authority's refusals (other actors, scopes, CLI mode, purposes, and every non-intake Broker action) and the verifier's prefix and mode requirements.

Answered during PR 1: no G1-11 qualification evidence is needed for the synthetic provider path. Admission requires the registry entitlement, Owner consent, policy revision, capacity and ledger reservation, and those are exactly what the profile exercises. The packaged binary's exclusion of the feature is proven behaviorally by the installed-prefix stage; a symbol inspection is not added.

Remaining limitations of PR 1: the initial budget ceiling still has no browser path (the journey seeds pre-human legacy history); the panel has no provider-consent UI yet (REST only); there is still no host command to create a project row (the journey uses the store directly). These are RC-05 inputs.
