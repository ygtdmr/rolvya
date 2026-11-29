---
status: Implemented backend (PR 1, #66) and Connected Control review/activation panel (PR 2); planner closed in production, synthetic planner test-only until RC-04
issue: https://github.com/ygtdmr/rolvya/issues/47
---

# Installed Owner planning and first activation (RC-03)

RC-03 connects the installed controller's authenticated human Owner to the frozen-plan lifecycle: an Owner requests a draft from the installed main planner, reviews the exact frozen graph, and activates it with a deliberate exact-action proof. The activated plan is then examined by the RC-02 control loop. In an initialized installation that loop **does not admit a task yet**: admission requires a registered, verified provider connection (G1-11), which only the RC-04 offline provider profile will supply. RC-03 proves the hand-off and that admission fails closed at exactly that gate. PR 1 ([#66](https://github.com/ygtdmr/rolvya/pull/66)) is the backend; PR 2 adds the Connected Control review and activation panel described under [Panel](#panel).

Owner-selected scope (2026-11-28): a Rust `PlanningAuthority` boundary with a test-only deterministic synthetic planner, model-backed planning deferred to RC-04; and two PRs (backend, then panel).

## Journey

```mermaid
sequenceDiagram
  participant O as Owner browser
  participant S as Installed HTTPS controller
  participant P as PlanningAuthority
  participant DB as SQLite
  participant L as RC-02 control loop
  O->>S: password login (fixture PKI)
  O->>S: project-binding (host-prepared approval)
  O->>S: POST plan/draft {goal}
  S->>DB: tx1 Owner scope + controller-assigned key
  S->>P: produce(key, goal) — outside every transaction
  P-->>S: untrusted PlanContent
  S->>S: key check + full Rust validation
  S->>DB: tx2 Owner scope again + stale-checked save_draft_in + plan_drafted audit
  O->>S: GET plan/review (graph, assignments, costs, budget)
  O->>S: POST plan/activation prepare → password → execute
  S->>DB: one tx: proof + head check + activate_in + action_committed audit
  L->>DB: pass over the active plan → blocked at provider verification (until RC-04)
```

## Components

- `crates/persistence-sqlite/src/orchestration/planning.rs` — `PlanningAuthority` (mode, `produce`, assignment `check`), `PlanningRequest` (controller-assigned key, bounded goal: 1–1024 bytes, no control characters except newline), `ClosedPlanning` (production default: produces nothing, accepts no assignment) and the `#[cfg(test)]` `SyntheticPlanner` over the existing R09 synthetic shape (`group-g{task-a,task-b} → task-c`).
- `crates/persistence-sqlite/src/lib.rs` — `save_draft_in` / `activate_in` perform the existing draft and activation transactions inside a caller-owned writer transaction. The public `PlanStore::save_draft` / `activate` wrappers keep their legacy `PlanAuthorization` check and now **refuse any human-bound project** (`human_project_bindings` row), so a legacy `owner_actor` callback can no longer draft or activate a plan that belongs to a human Owner.
- `crates/persistence-sqlite/src/controller_keys/human_auth/sessions/owner/planning.rs` — `HumanAuth::request_plan_draft` and `HumanAuth::plan_review`.
- `owner.rs` / `owner/governance.rs` — a new exact owner action, `Payload::PlanActivation { plan_id, version, fingerprint }`, with its own canonical digest framing (`plan_activation`). `validate_target` and `execute_owner_action` require the project's current head to be exactly that draft and no plan to be active; execution calls `activate_in` with the action id as the idempotent activation request and the verified human Owner as the recorded actor. `GovernanceReceipt` gains `activation_sequence`.
- `https/plan.rs`, `https/budget.rs`, `https/routes.rs` — the browser ceremony is generic over a narrow proposal kind (`PanelActionKind::{Budget, PlanActivation}`); no generic Owner capability is exposed.

No migration is added. Published migrations 0001–0025 are unchanged: the plan tables, activation receipts and owner-action tables already enforce the needed invariants.

## REST surface (schema 1)

| Route | Method | Who | Effect |
| --- | --- | --- | --- |
| `/api/control/v1/projects/{p}/plan/draft` | POST `{goal, confirm:true}` | Owner | Planner draft, validated and frozen; `plan_drafted` audit. `409 plan_head_changed` once a plan is active or the head changed. Closed planner: `503`. |
| `/api/control/v1/projects/{p}/plan/review` | GET | Owner | Current head (draft or active), re-validated: tasks with parent/kind/dependencies/acceptance/model/effort/access mode/expected total (never instructions, context or connection references), optimistic/expected/pessimistic totals split into AI API/compute/storage/transfer, planning mode, approved budget (`null` if none). No head: `404 no_plan`; a head the installed assignment policy cannot re-validate: `503`. Non-Owner: `403`. |
| `/api/control/v1/projects/{p}/plan/activation` | POST stages `prepare`/`password`/`email`/`email_confirm`/`execute` with `{planId, version, fingerprint, confirm:true}` | Owner | Same fresh-proof ceremony as the budget increase; `execute` returns `activationSequence`. |
| `/api/control/v1/projects/{p}/plan/activation/{action}` | GET | Owner | Recorded state, proof expiry and `activationSequence` for a lost acknowledgement. |

## Guarantees and evidence

| Concern | Behavior | Test |
| --- | --- | --- |
| Installed journey | Real password login over installed HTTPS → binding → draft → review → exact-action activation → Owner budget increase → the RC-02 loop keeps ticking over the activated plan; a pass over it blocks `task-a`/`task-b` **only** with `AwaitingProviderVerification`; zero attempts and scheduler events; snapshot shows the activated plan | `operations::tests::plan::installed_owner_login_bind_plan_review_activate_and_loop_handoff` |
| Unauthenticated | Draft, review and activation are refused (`401`/`403`) | same |
| Editor / Viewer | Cannot draft, review, prepare or execute an activation; an Owner-prepared action cannot be executed from another member's session | `editor_viewer_and_closed_planner_cannot_draft_review_or_activate` |
| Replay | A consumed proof cannot create a second activation (library and HTTPS) | `owner_drafts_reviews_and_activates_the_exact_frozen_plan_once`, installed journey |
| Stale / substituted | A newer draft makes the reviewed revision stale without consuming the proof; a substituted fingerprint is a different action | `stale_or_substituted_revision_does_not_consume_the_proof` |
| Untrusted planner | Re-keyed, cyclic, dangling or unauthorized-model output is never stored and records no audit | `untrusted_planner_output_is_never_stored_when_invalid_or_rekeyed` |
| Freeze | After activation, plan/task/receipt mutation is rejected by the existing SQLite triggers; a further draft is `409` | `frozen_active_graph_rejects_every_mutation`, installed journey |
| Legacy bypass | `PlanStore::activate` with a permissive legacy policy is `Forbidden` on a human-bound project | `legacy_plan_authority_cannot_draft_or_activate_a_human_bound_project` |
| Provider gate | An initialized installation never falls back to the legacy synthetic provider path; with no verified provider connection, admission is refused even with budget and an active plan | installed journey |
| Production | `ControllerService::prepare` composes `ClosedPlanning` and `ClosedRuntime`; drafting is unavailable | `editor_viewer_and_closed_planner_…` (closed planner) |

## Limitations

- **First task admission** in the installed service was moved to RC-04 ([#48](https://github.com/ygtdmr/rolvya/issues/48)). It is now proven in the offline-validation composition through a verified offline provider connection; see [offline-validation profile](offline-validation-profile.md). The production composition still admits nothing.

- **No production planner.** Production composes only `ClosedPlanning`. RC-04 adds a main planner over a simulated model endpoint in the offline build only ([offline-validation profile](offline-validation-profile.md)). A production planner needs its own review, including how a paid planning call is bounded and reserved.
- **The installed journey is an in-process fixture**, not the packaged binary: the same `ControllerService` with the test-only synthetic planner and runtime injected through `fixture_with`. Packaged-binary acceptance remains RC-05 ([#49](https://github.com/ygtdmr/rolvya/issues/49)).
- **Initial budget ceiling has no browser path.** The existing browser budget ceremony refuses `expectedVersion` 0, so it can only increase an existing ceiling. The journey seeds a 1-minor-unit ceiling through pre-human legacy history before enrollment. This gap predates RC-03 and needs an Owner decision before the panel can be used from an empty ledger.
- **One active plan per project.** Supersession is not implemented; a draft request after activation is refused.
- Drafts use the fixed plan id `main`; a different pre-existing draft identity is refused rather than replaced.

## Panel

When an authorized project's snapshot is unavailable, the panel asks `GET …/plan/review`, which only an Owner can read. A transient snapshot failure on a project that already has an active plan must not look like an empty project: the first CI run of PR 2 caught exactly that (a WebKit snapshot `503` on `project-a` showed the draft form), so only an explicit `404 no_plan` offers a draft.

| Review result | Panel |
| --- | --- |
| `200` draft | Frozen plan under review: plan id/version/fingerprint, task-count/expected-cost/approved-ceiling/planner metrics, the existing read-only `TaskGraph` and accessible `TaskTree` (shared Elements, same tabs as Projects), a cost-scenario `DataTable` by category, and an **exact activation** ceremony |
| `200` active | "Plan is active" with a snapshot reload; never a draft request |
| `404 no_plan` | Bounded draft request (goal ≤ 1024 bytes, explicit confirmation); a closed planner reports that drafting is unavailable |
| `403` | "Awaiting Owner plan activation" with no draft details |
| other, including `503` | "Plan review unavailable" with retry; nothing is inferred |

The fresh-proof ceremony is now one shared Element (`features/exact-action.tsx`: `useExactAction` + `ExactActionSteps`) used by both the budget increase and the plan activation; the budget UI keeps its exact wording and behavior. A committed activation refreshes into the ordinary project snapshot. Demo builds cannot draft or activate. The review read uses a 1 MiB response bound (other session reads keep 16 KiB).

Evidence: unit tests `src/api/plan.test.ts` (projection parsing, dangling/unbounded rejection, draft receipt) and `src/features/plan-activation.test.tsx` (exact revision shown, demo cannot activate, non-Owner sees no details, draft request, unconfirmed read). Playwright `planning Owner drafts, reviews and activates the exact frozen plan` runs against the real Rust HTTPS driver with the test-only synthetic planner (`ROLVYA_BROWSER_FIXTURE_PLANNING`) on the bound, unplanned `project-b`: draft → review (graph and hierarchy) → no snapshot yet → exact activation with password proof → snapshot of the activated plan → second draft `409`.
