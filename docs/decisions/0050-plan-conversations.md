# ADR 0050 — Plan conversations: listed goals, reversible archive and draft deletion

Status: **Approved 2026-12-07; implemented in the controller and `apps/web/`; not yet released**
Date: 2026-12-07
Owner instruction: After using the local offline demo, the Owner asked for chat-style session management in the Projects panel: new conversation, delete, archive and similar. Offered three models, the Owner chose **"plan conversations"**. Told that a new plan cannot be requested beside an active plan, the Owner chose to **keep the current rule** and leave plan-version supersession open.

## Context

The Projects panel shows the plan as a narrative thread next to the graph, which reads like a chat. There was no conversation behind it:
- the controller did not store the planning goal;
- the snapshot sent `project.goal` as an empty string, so the panel drew an empty bubble.

Constraints already in force:
- Activated plans are frozen by triggers.
- Governance and activity events are append-only.
- A project has at most one active plan.
- The planner refuses a new draft once a plan is active (`next_key` returns `Conflict`).
- Plan-version supersession is an open question ([task model](../architecture/task-model.md)).

## Decision

1. **A conversation is one stored plan version** and the goal it was requested with. There is no free-form model chat and no browser-only history.
2. **Storage.** Migration `0029_plan_conversations.sql` adds `plan_conversations`, which holds:
   - `goal` (at most 1024 bytes, the planner's bound);
   - `created_at`, `archived_at` and `deleted_at`.

   The schema enforces the rules:
   - a goal is never rewritten, except when it is cleared by deletion;
   - a tombstone is final;
   - rows are never deleted;
   - the conversation of an active plan cannot be marked deleted.
3. **New conversation = new draft request** through the existing `POST …/plan/draft`. Each request gets a new version number. A number is never reused, including the number of a deleted draft. The new draft becomes the head.
4. **List.** `GET …/plan/conversations` is Owner-only, newest first, and returns at most 200 entries. Each entry carries:
   - version, fingerprint, state (`draft` or `active`), head flag;
   - the recorded goal, or `null` for versions drafted before this change;
   - archive state.

   The response also says whether a draft can be requested now. If not, it gives the reason: `active_plan` or `other_plan`.
5. **Archive.** `POST …/plan/conversations/archive` is Owner-only, reversible and idempotent. It records `plan_archived` or `plan_unarchived` in the governance events. It changes nothing about the plan or its execution, and an active plan can be archived.
6. **Delete.** `POST …/plan/conversations/delete` is Owner-only and requires the exact fingerprint and `confirm: true`. Only a never-activated draft can be deleted:
   - its plan rows and goal are removed;
   - a tombstone keeps the version number;
   - `plan_draft_deleted` is recorded with the fingerprint;
   - if it was the head, the newest remaining version becomes the head, or none.

   An active plan is refused with `409 plan_active`. Activity history is never removed.
7. **Reading older versions.** `GET …/plan/review/{planId}/{version}` returns any stored version with `head` and `goal`. Only the head draft can be activated, as before.
8. **Snapshot.** `project.goal` carries the active plan's recorded goal, or an empty string. The panel hides an empty goal instead of drawing an empty bubble.
9. **No supersession.** In a project with an active plan, "New plan" is disabled and says why. Supersession stays an open architecture question, tracked in [#97](https://github.com/ygtdmr/rolvya/issues/97). This ADR does not decide it.

## Consequences

- The Owner can see what each plan was requested for and can clean up drafts. No spending, admission or activation authority changes.
- Archive and deletion are plain Owner actions with CSRF and explicit confirmation. They are not exact-action ceremonies, because neither can start, stop or pay for anything.
- Plans drafted before this migration have no recorded goal and are listed as "Goal not recorded".
- Editors and viewers do not see the list. The goal of the active plan reaches them only through the snapshot.

## Verification

Implemented, with tests:
- `owner::tests::plan`: list, archive, deletion, version non-reuse, active plan kept, Owner-only, snapshot goal.
- `operations::tests::plan`: the HTTPS routes, unauthenticated refusal and path validation.
- Migration replay tests.
- Web parser unit tests.
- The real-controller browser journey in `tests/controller.spec.ts`.

Not yet done: physical-device and screen-reader certification of the new list.
