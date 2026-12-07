---
title: v3 live simulation demo and visual polish
status: implemented (branch codex/v3-panel, not merged)
date: 2026-12-07
tags: [frontend, demo, simulation, motion, sign-in]
---

# v3 live simulation demo and visual polish

## Intent

After using the v3 demo on 2026-12-07 the Owner asked for:

1. The animations of the v2 panel back ("öncekide çok güzel animasyonlar vardı").
2. In the Projects plan diagram, hiding the conversation panel makes the diagram taller than the screen.
3. The focus design of every input is too heavy.
4. A very good demo that simulates the live product, so the Owner can find what is missing. Nothing in it may be restricted: everything the documentation describes must be doable in the demo, simulated. Real integrations come later, in the live product.
5. The gradient card background looks unfinished; use a good gradient design.
6. A very good sign-in screen: a beautiful illustration on the left, the form on the right.

## Goals

- One motion system in `tokens.css`: page and card entrance, staggered lists, growing bars, drawn lines, live pulses for running and waiting states, toast and sheet motion. All durations come from the motion tokens, so the reduce-motion switch and the system setting stop them.
- A fixed-height plan workspace whose height does not depend on the conversation panel.
- One quiet focus treatment for text inputs, text areas and selects (border colour plus a thin soft ring); buttons and links keep the visible outline.
- A layered mesh gradient for the highlight card, built from the brand blues, with grain-free CSS only (strict CSP, no images).
- A split sign-in screen: an original hand-written SVG illustration of orchestrated agents on the left (hidden on phones), the form on the right. The accepted logo stays where it is approved; no new logo placement.
- A live simulation in the demo build only.

## The simulation (demo build only)

- `src/sim/` holds an in-browser simulated controller. It never ships in the production bundle: it is reachable only through `__DEMO__` branches that Rolldown removes.
- `humanSession` resolves to the simulated session in the demo. It implements the same public methods as `BrowserSession`: sign-in (password, authenticator code, recovery code, email link or code), renew, sign-out, plan draft, review, conversations, archive and delete, plan activation and the budget increase with the same prepare, proof and commit ceremony. The UI code paths are the production ones.
- The demo `ReadSource` reads the simulation state. A clock advances it: ready tasks are admitted against budget headroom, attempts run on simulated workers, verification accepts or rejects them, a failure is retried as a new attempt of the same task, costs settle with delay, results are published as simulated pull requests, and every change is written to the activity log and pushed to the panel as an invalidation. When headroom runs out, new admission pauses until the Owner raises the ceiling.
- Features the controller does not provide yet get a typed `extras` service. In production it is absent and the UI keeps saying "not provided by this controller yet". In the demo it is simulated: create a project with a remote repository, connections (add, verify, revoke), task retry and pause, account security (password change, authenticator enrolment, session list and revocation), notifications, and workspaces (create, members, invitations, roles, admin elevation to project Owner with step-up, audit and Owner notification, per ADR design O4 to O6).
- The simulation state persists in local storage under `rolvya.sim.v2`. A demo control (pause, 1×, 4×, 16×; reset) sits in the demo banner.
- Demo sign-in accepts the printed demo credentials only; the authenticator step accepts the shown demo code. Nothing leaves the browser.

## Non-goals and constraints

- No production behaviour changes, no new controller endpoints. The `extras` method names are a UI proposal for Part B and later work, not an API contract.
- Strict CSP, ADR 0051 budgets, i18n in five languages and WCAG 2.2 AA still hold.
- Never present simulated results as real: the demo banner stays visible on every screen.

## Implementation notes (2026-12-07)

- Demo credentials: `owner@rolvya.demo` / `demo-password`; authenticator code `246810`. The sign-in screen shows them with a fill button in the demo build only.
- Seed: workspace "Rolvya Labs" (you are admin) with Atlas (active plan, close to its ceiling so admission pauses soon), Relay (draft plan to review and activate) and Nova (no plan); workspace "Northwind client" (you are a member and project editor).
- Task identifiers follow the panel's id rule (`G1-1`, not `G1.1`); a dotted id was dropped by route validation, so task deep links did not open.
- `useExtras()` returns a fresh object per simulated change. The React Compiler memoizes reads such as `x.speed()` on a stable object, so the speed control did not update in the built demo although unit tests (no compiler) passed.
- The simulation writes local storage 400 ms after a change and also on `pagehide`, so a reload inside that delay keeps the sign-in.
- Radix modal dialogs injected a runtime `<style>` for the scroll lock, which the strict CSP refused on every modal open. `react-style-singleton` is aliased to an inert stand-in (`src/platform/style-singleton.ts`) and the lock rule lives in `tokens.css`.
- Contrast fixes found by axe once every screen was reachable in the demo: the danger button text in dark mode (new `--color-on-critical`), graph node footers and timestamps (`subtle` to `muted`).
- `verify-dist` refuses simulation markers in a production distribution; `dist-demo` is exempt.

## Owner feedback round (2026-12-07, evening)

- Projects opens on the Plan tab; Overview is second. The plan panel takes about a quarter of the width (16 to 22rem) and starts closed below 1440 px, so the diagram is larger; the workspace is taller.
- Selecting a graph node no longer scrolls the page to the top (`resetScroll: false` on task selection; regression test in `panel.spec.ts`).
- The execution task sheet opens at the latest state; only transitions arriving while it is open animate, and the replay button plays the whole history. A task facts card (model, dependencies with status, scope, acceptance criteria) fills the sheet.
- Codes are entered in one box per digit (`OtpField`): 6 for the authenticator, 8 for email, matching the controller's 8-digit email codes. The demo used a 6-digit email code, which the 8-digit field refused.
- The email method asks for the address only and the controller sends a code. A message with both a link and a code needs a controller change (one challenge per message today, and a 60-second per-account cooldown), so the browser no longer requests a link message; the controller test for link sign-in fails until that change or an Owner decision.
- A shared `Select` (Radix menu radio group; the Radix Select injects a `<style>` the strict CSP refuses) replaces native selects. Every clickable element shows the pointer cursor. The sign-in page is white in the light theme. Task tree rows no longer overflow phones.


## Owner feedback round 3 (2026-12-07, night)

- The Owner chose option A for the email: the controller now sends one email with a link and an 8-digit code (migration `0030_email_link_and_code.sql`; details in [human primary authentication](../../development/human-primary-authentication.md)). The panel requests a link email and accepts its code; the demo mirrors this.
- The task lifecycle diagram zooms from 100 % to 300 % (buttons under the diagram, pinch, Ctrl or Cmd + wheel) and pans by dragging its background; a plain wheel still scrolls the page. The task sheet cards keep a 10 px gap.
- The command palette field no longer gets the text-field focus ring; the palette itself is the focused surface. The same opt-out applies to the budget amount field (its wrapper shows focus) and the hidden code input.
- Languages: QA pseudo-locales removed; French, Russian and Arabic added (Arabic right to left, Latin digits).

## Owner feedback round 4 (2026-12-07, night)

- The "Reduce motion" switch is removed from display settings; the panel follows the system setting only.
- Selecting a task in the hierarchy tree aligns the plan workspace with the top of the screen, and the inspector takes focus without scrolling the page.
