---
title: v3 panel redesign, frontend stack and workspaces
status: Approved design (Owner, 2026-12-07); not implemented
category: design
date: 2026-12-07
tags: [frontend, design, tailwind, workspaces, roles, authorization]
---

# v3 panel redesign, frontend stack and workspaces

This document is a design, not a record of implemented work. Nothing described here exists in code yet.

## Intent

The Owner wants three things:

1. A new look for the web panel, taken from four reference images.
2. A stronger frontend foundation built on the best, fastest current libraries. The Owner named Tailwind CSS as an example.
3. Workspaces and roles. Each workspace owns its own projects. Users get roles, and each workspace has its own admin who manages it.

The Owner's words (2026-12-07):

- "frontend tasarımını değiştirelim … front-end deki en iyi en hızlı kütüphaneleri kullanalım ki front-end altyapısı çok iyi olsun (tailwind.css) gibi"
- "workspace eklemek her workspace'in kendine ait projeleri olması; kullanıcılar arasında rol dağılımı, admin kullanıcının her şeyi yönetmesi"
- "uygulamanın tek bir js olmasına gerek yok, yeterki en iyi kütüphaneler kullanılsın, sonrasında sw.js desteği eklersin"

## Decisions made by the Owner in this conversation

| # | Decision |
| --- | --- |
| O1 | Redesign the panel from the four images in `target/` (`IMG_6696.JPG` to `IMG_6699.JPG`, gitignored). |
| O2 | **Drop the single application JS rule of [ADR 0043](../../decisions/0043-single-bundle-browser-platform-and-ux-boundary.md).** Code splitting is allowed. Choose the best libraries. Rebuild `sw.js` support afterwards. |
| O3 | Workspaces own projects. |
| O4 | **Admin scope, option 2.** A workspace admin manages members, roles, projects and the workspace. Money and plan approvals stay with the project Owner ([ADR 0024](../../decisions/0024-project-human-roles.md), [ADR 0034](../../decisions/0034-owner-action-bound-reauthentication.md)). The admin may grant themselves the project Owner role. This requires step-up re-authentication, writes an audit record and notifies the existing project Owners. |
| O5 | **Each workspace has its own admin.** There is no installation-wide super admin. |
| O6 | **Workspace creation, option (a).** Any signed-in user may create a workspace and becomes its admin. |
| O7 | The workspace model in "Part B" below was confirmed as correct ("model doğru"). |

## Goals

- The panel looks like the reference images: same layout grammar, same visual language, in light and dark themes. It uses Rolvya's own brand and never copies the reference product's name, logo or data.
- The frontend foundation is fast to build on: utility CSS, accessible primitives, typed routing, server-state caching, a chart toolkit.
- Workspaces with Admin and Member roles, enforced on the server for every request.
- Everything shown as working is backed by a real controller endpoint.

## Non-goals

- No new top-level navigation section. [ADR 0042](../../decisions/0042-five-section-web-panel-navigation.md) keeps exactly five.
- No change to project roles (Owner, Editor, Viewer) or to who approves money and plans.
- No installation-wide super admin and no public sign-up.
- No AI-generated "insights". The reference images show "Pattern found" and "Suggested fix" cards; Rolvya has no engine that produces such findings.
- The offline service worker (`sw.js`) precaching is rebuilt after the redesign, not during it (O2).

## Anti-goals (failure even if it "works")

- A card, chart or button that looks functional but has no backend behind it. The [ADR 0049](../../decisions/0049-v2-panel-visual-direction.md) honesty rule still holds: show "not provided by this controller yet".
- A workspace admin who can approve a budget increase or activate a plan without first becoming project Owner through step-up.
- A leak between workspaces: a project, member, connection or event of workspace A visible from workspace B.
- A weaker CSP than today (no `unsafe-inline`, no `unsafe-eval`, no new third-party origins).
- Lost accessibility: WCAG 2.2 AA, keyboard paths, reduced motion and the accessible task hierarchy beside the DAG all stay.

## Constraints that still hold

- Rust-only backend ([ADR 0004](../../decisions/0004-control-plane-language.md)); SQLite is the only authoritative store ([ADR 0005](../../decisions/0005-authoritative-database.md)).
- React + TypeScript + Vite + React Flow for the read-only DAG, with a separate accessible hierarchy (ADR 0043, other than the single-JS rule).
- Five sections (ADR 0042). The finalized logo is never replaced, recolored or animated. **Every new logo placement is asked first.**
- Project-scoped roles and the hard budget gate (ADR 0024, [ADR 0010](../../decisions/0010-inflight-budget.md), ADR 0034). Owner-controlled invitations ([ADR 0029](../../decisions/0029-owner-controlled-project-invitations.md)) are extended, not replaced.
- Locales: English bundled; Turkish, German, Spanish and Japanese as on-demand catalogs.
- Panel copy states guarantees, not internals (no "SQLite" in UI text).

## Approaches considered

### Frontend foundation

| Approach | Trade-off | Outcome |
| --- | --- | --- |
| Keep the single-JS pipeline; add Tailwind into it; React Aria primitives; hand-written SVG charts | Smallest change to the artifact contract, but rules out lazy routes, `lucide-react` and many libraries; bundle grows with every screen | Rejected after O2 |
| **Code-split Vite app: Tailwind v4, shadcn/ui on Radix, TanStack Router/Query/Table/Virtual, visx charts** | Best-in-class ecosystem and fastest path to the reference look; needs a new artifact contract, Rust asset loader changes and an SPA fallback route | **Chosen** (agent's call, Owner delegated the "how") |
| Meta-framework (Next.js, Remix) | Server rendering would need a Node.js backend, forbidden by ADR 0004 | Rejected |

### Admin authority

| Option | Trade-off | Outcome |
| --- | --- | --- |
| Admin is implicit Owner of every project | Simple, but moves the money authority and changes ADR 0024 | Rejected by the Owner |
| **Admin manages people, roles, projects and the workspace; money and plans stay with project Owners; self-elevation via step-up and audit** | Keeps a single money gate and full traceability | **Chosen by the Owner (O4)** |

### Workspace creation

| Option | Trade-off | Outcome |
| --- | --- | --- |
| **Any signed-in user; creator becomes admin** | Easy switching and creation from the sidebar; spending still needs connections and an approved budget | **Chosen by the Owner (O6)** |
| Host command only | Tighter, but no in-app creation | Rejected |

---

## Part A — Frontend foundation and visual redesign

### A1. Stack (agent's call)

| Concern | Library | Why |
| --- | --- | --- |
| Build | Vite 8 (existing) with code splitting | Already in use; route-level chunks |
| UI runtime | React 19 + React Compiler | Automatic memoization |
| Styling | Tailwind CSS v4 via `@tailwindcss/vite` | Design tokens in `@theme`; one hashed CSS file; replaces the 5,831-line hand-written `app.css` |
| Primitives | shadcn/ui components (copied into the repo) on Radix | Accessible, Tailwind-native, owned source |
| Variants | `class-variance-authority`, `tailwind-merge`, `clsx` | One variant system for all Elements |
| Routing | TanStack Router, browser history | Typed routes, route-level lazy loading, validated search params for filters |
| Server state | TanStack Query | Caching, retries, SSE events invalidate queries |
| Tables | TanStack Table + TanStack Virtual | Sort, paging, long lists |
| Charts | visx (`@visx/scale`, `@visx/shape`, `@visx/pattern`, `@visx/tooltip`) | Hatched pattern fills, beeswarm, waterfall and step lines are easy to build |
| Graph | `@xyflow/react` (existing) | Read-only DAG, required |
| Motion | `motion` | Respects `prefers-reduced-motion` |
| Icons | `lucide-react` | Tree-shaken; only used icons ship |
| Fonts | `@fontsource-variable/inter`, `@fontsource/ibm-plex-mono` | Served from the same origin; removes `cdn.jsdelivr.net` from the CSP |
| Command palette | `cmdk` (shadcn Command) | `⌘K` search from the sidebar |
| Forms | `react-hook-form` + `zod` | Sign-in, settings, invitations |
| Date range | `react-day-picker` (shadcn Calendar) | Only where an endpoint accepts a range |
| i18n | Existing `src/i18n` catalogs | Works already; no reason to replace |
| Tests | Vitest, Testing Library, Playwright, axe (existing) | Unchanged |

Each new dependency is pinned to an exact version and listed in `THIRD_PARTY_NOTICES.md` by the existing licence script.

### A2. Artifact and security contract changes

- New ADR (proposed number 0051) supersedes ADR 0043's single-JS rule and ADR 0049's visual direction. It records O1, O2 and the stack above.
- Distribution layout: `index.html`, `assets/*.[hash].js`, `assets/*.[hash].css`, `assets/*.[hash].woff2`, plus the existing brand SVGs, locale catalogs, `manifest.webmanifest` and `sw.js`.
- CSP becomes: `script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self'`. Still no `unsafe-inline`, no `unsafe-eval`. `style-src-attr 'none'` stays: React and Radix set styles through the CSSOM, which CSP does not block. A browser test must confirm that no Radix or visx component sets a `style` attribute.
- `scripts/verify-dist.mjs` is rewritten: every emitted file is content-hashed, has an allowed type, and is referenced from the Vite build manifest. No source maps, no inline scripts or styles, no external URLs.
- Rust browser asset loader: accept the hashed `assets/` files above, with per-type size limits, and reject everything else. Add an SPA fallback: a `GET` for a non-API, non-asset path returns `index.html`.
- `sw.js`: the redesign keeps today's worker behavior, which skips precaching unknown files. Precaching the chunk list from the Vite manifest is a follow-up (O2).

### A3. Visual language (from the reference images)

- **Frame:** light grey page; one large app surface with ~28px corner radius; near-white cards with 1px light borders, ~20px radius, almost no shadow.
- **Sidebar (~240px):** brand at the top (placement needs Owner approval, see Q1), collapse button, `⌘K` search field, primary links, an "Analyze"-style secondary group label, bottom group (Notifications with count badge, Settings, Help), user card (avatar, name, "Role · Workspace", overflow menu). Active link is a dark filled pill with white text. Thin-stroke icons.
- **Page header:** very large light-weight title (~48px). Right side: range picker with a muted "vs previous" comparison, scope filter, export or share. Detail pages add a breadcrumb, a status chip next to the title and a meta line.
- **Cards:** 20px medium title, grey subtitle, circular overflow button or "Link >" action top right.
- **KPI:** huge light number (~72px), delta chip (pink down triangle, green up triangle), "vs …" caption, one explanatory sentence, progress bar, then label/value/delta rows.
- **Data marks:** hatched (diagonal stripe) fills are the signature. Blue means normal, pink means loss or critical, green means on target, grey means target or neutral. The latest value uses a solid fill. Chart types: hatched bars, waterfall, beeswarm dot strip with a counted legend and a hover pill, step line with annotation pills.
- **Semantic colours:** neutral grey scale plus pink (critical), orange (at risk or waiting), light blue (below target), blue (primary data), green (on target). Exact values are tuned in tokens and checked with the dataviz contrast validator.
- **Highlight card:** dark blue to cream to orange gradient, translucent shapes, a small chip, a counter, a large number, one sentence and a white call-to-action pill. At most one per page.
- **"Needs you" list:** coloured circular icon, title, grey second line, chevron.
- **Table:** two-line rows, right-aligned tabular numbers, inline mini hatched bar, dot-and-text status chip, raised white hover row, search, Filters, "Showing x of y", numbered paging.
- **Type:** Inter (variable) with tabular numerals; IBM Plex Mono for identifiers and hashes.
- **Dark theme:** derived from the same tokens. System, Light and Dark settings stay.

### A4. Navigation and screens

```
Sidebar
├─ [brand]                                  (Q1)
├─ Workspace switcher (avatar, name, chevron)  → list, search, "Create workspace"
├─ Project switcher                          → projects of this workspace the user can read
├─ Search ⌘K
├─ Projects · Execution · Costs & Approvals · Connections · Results & Activity
├─ ─────────
├─ Notifications (badge)  Settings  Help
└─ User card: name, "Role · Workspace", menu (account, sign out)
```

| Section | Reference screen | Content |
| --- | --- | --- |
| Projects | Overview (`IMG_6696`) and detail (`IMG_6699`) | Project overview: budget headroom KPI, task progress, "Needs you" list (pending approvals, blocked attempts), highlight card only for a real pending item; Plan tab with the React Flow DAG, the accessible hierarchy and plan conversations (ADR 0050) |
| Execution | Jobs (`IMG_6697`) | Beeswarm of attempts by state; task table (lowest progress or blocked first); task detail keeps the attempt state machine, restyled |
| Costs & Approvals | Overview waterfall | Waterfall: ceiling, settled, reserved, unbilled, headroom; pending budget request card with step-up approval; cost-over-time bars only if an endpoint provides the series |
| Connections | Detail cards | Workspace connections and their per-project grants; status chips; change actions disabled with their reason where no endpoint exists |
| Results & Activity | Trends (`IMG_6698`) | Result provenance; activity feed ordered by ledger sequence; trend charts only where data exists |
| Settings > Workspace | — | General (name, avatar), Members, Invitations, Projects (create, archive); admin only for changes |
| Account | — | Existing account pages, restyled |
| Sign-in | — | Existing flows, restyled; lockup as approved in ADR 0049 |

Filters and ranges live in the URL search params. A control is shown only when the controller accepts that filter.

### A5. Code organisation

- Keep the non-visual core unchanged where possible: `api/`, `auth/session.ts`, exact-action logic, `platform/`, `testing/demo.ts`.
- New `src/components/ui/` for shadcn Elements, `src/components/charts/` for visx charts, `src/routes/` for TanStack routes, `src/styles/tokens.css` for Tailwind `@theme`.
- Remove the old `styles/app.css`, the custom styles pipeline and the hash router once each screen is ported.

---

## Part B — Workspaces and workspace roles

### B1. Model (confirmed by the Owner, O3 to O7)

- **Workspace:** owns projects, members, settings and connections.
- **Connections** belong to a workspace. Today, provider connections are installation-level with per-project grants (`provider_project_grants`, migration `0012`). After the change, a grant is allowed only to a project in the same workspace.
- **Membership:** a user may belong to several workspaces.
- **Workspace roles:** `admin` and `member`. Membership alone opens no project; project access still comes from a project role (`owner`, `editor`, `viewer`).
- **Admin can:** invite and remove workspace members; change workspace roles; create and archive projects; assign project roles in the workspace's projects; manage the workspace's connections and settings.
- **Admin cannot:** approve budget increases or activate plans unless they hold the project Owner role. To get it, the admin performs a self-elevation: step-up re-authentication (ADR 0034), an audit record, and a notification to the project's existing Owners.
- **Last admin rule:** the last admin cannot leave or be demoted. A workspace without an admin can be recovered only by a host command on the controller.
- **Creation:** any signed-in user can create a workspace and becomes its admin (O6).
- **Invitations:** ADR 0029 one-use, expiring invitations extend to workspaces. A project Owner can add only members of the same workspace to their project.
- **Removal (agent's call):** removing a user from a workspace also deactivates all of that user's project memberships in that workspace.
- **Project Owners (agent's call):** an admin may assign Editor and Viewer freely. Adding a project Owner requires step-up. An admin cannot remove or demote a project's last Owner.
- **Visibility (agent's call):** members see the workspace member list (name and role only). Invitations and settings are visible to admins only.
- **Migration:** existing projects move into one default workspace. The installation's first user becomes its admin. Existing project memberships remain unchanged.

### B2. Backend (Rust, SQLite)

- New ADR (proposed number 0052) records B1 and amends ADR 0029 (workspace invitations) and ADR 0049 ("organizations are not introduced").
- Migration `0030_workspaces.sql` (number after `0029_plan_conversations.sql`):
  - `workspaces`, `workspace_memberships` (role, state, version), `workspace_invitations`;
  - a non-null `workspace_id` on `projects` and on provider connections, back-filled to the default workspace;
  - a constraint so that project grants stay inside one workspace.
- Authorization: extend `HumanAuth` (`crates/persistence-sqlite/src/controller_keys/human_auth/sessions/owner.rs`) with a workspace scope beside `project_scope`. Every project check also verifies that the project belongs to a workspace in which the user is an active member. New `OwnerAction` payloads cover workspace role changes and admin self-elevation.
- API, under `/api/control/v1/`:
  - `workspaces`: list and create;
  - `workspaces/{id}`: read and update settings;
  - `workspaces/{id}/members`: list, change role, remove;
  - `workspaces/{id}/invitations`: create, list, revoke, redeem;
  - `workspaces/{id}/projects`: list and create;
  - `projects/{id}/elevate`: admin self-elevation with step-up.
  - The existing `projects` routes stay and gain the workspace check.
- Activity: workspace actions are written to an append-only workspace activity log, like the project activity log ([ADR 0030](../../decisions/0030-project-activity-audit-log.md)).

### B3. Frontend

- Workspace switcher, workspace creation dialog, Settings > Workspace pages, the elevation dialog with step-up, and the "Role · Workspace" user card.
- Every admin-only control is hidden for members, and the server still enforces the rule.

---

## Delivery order

1. **Part A** first, in one PR (see the Owner's preference for few, larger PRs): ADR 0051, stack, artifact and CSP changes, Rust asset loader and SPA fallback, all screens restyled. The workspace switcher shows only the current default context, labelled honestly.
2. **Part B** second, in one PR: ADR 0052, migration, authorization, API, frontend.
3. **Follow-up:** `sw.js` precaching of the chunk list (O2).

PR #98 (`codex/plan-conversations`) is open. Part A starts from `main` after #98 merges, or stacks on it if #98 is still open.

## Verification

- Unit and component tests (Vitest) for every Element, chart scale and route loader.
- Playwright plus axe on every screen in light and dark themes, at desktop and mobile widths.
- A CSP browser test: there are no violations, and no `style` attributes in the DOM after the main flows.
- The rewritten `verify-dist` passes, and the Rust asset loader tests cover the new file types and the SPA fallback.
- Part B: SQLite migration replay tests; authorization tests for each matrix row (admin, member, cross-workspace denial, last admin rule, self-elevation with and without step-up); API tests.
- `cargo fmt`, `clippy` and the targeted tests run locally; the full gate runs in CI.

## Left to the builder

- Exact token values, spacing scale and dark-theme tuning.
- Component file layout inside `src/components/`.
- Whether a chart is shown for a given section, decided by whether the controller provides the data.

## Logo placement (Owner-approved 2026-12-07)

- **Q1 — logo placement in the sidebar. Approved by the Owner ("onaylıyorum").** The reference puts the brand at the top of the sidebar, and every new logo placement needs the Owner's approval. Proposal: the same horizontal lockup as sign-in and the ADR 0049 top bar, reversed in the dark theme. When the sidebar is collapsed, the light app-icon tile is shown instead.
