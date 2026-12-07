# v3 Panel Part A (frontend stack and redesign) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the panel's single-bundle, hand-written-CSS frontend with a code-split Tailwind/shadcn/TanStack stack and restyle every screen after the four reference images, with the controller serving the new distribution.

**Architecture:** Vite emits one entry (`app.<hash>.js`), lazy route chunks (`chunk-<hash>.js`), one stylesheet (`app.<hash>.css`) and self-hosted fonts (`font-<hash>.woff2`) into the existing flat directory. The Rust controller, operations digest and release manifest accept exactly those names, and an SPA fallback serves `index.html` for route paths. In the browser, TanStack Router owns the URLs, TanStack Query caches the existing `ReadSource` calls, and the screens are built only from shared Elements (`src/components/ui`) and charts (`src/components/charts`).

**Tech Stack:** Vite 8, React 19 + React Compiler, TypeScript 6, Tailwind CSS v4 (`@tailwindcss/vite`), Radix primitives (shadcn/ui source copied by hand), `class-variance-authority`, `tailwind-merge`, `clsx`, TanStack Router/Query/Table/Virtual, visx, `motion`, `lucide-react`, `cmdk`, `react-hook-form` + `zod`, `@fontsource-variable/inter`, `@fontsource/ibm-plex-mono`, `@xyflow/react` (kept). Rust: Axum controller in `rolvya-persistence-sqlite`, `rolvya-release`.

**Spec:** [docs/superpowers/specs/2026-12-07-v3-panel-and-workspaces-design.md](../specs/2026-12-07-v3-panel-and-workspaces-design.md) (Part A). Part B (workspaces) gets its own plan after this one ships.

## Global Constraints

- Branch `codex/v3-panel`, from `main` after PR #98 merges (stack on `codex/plan-conversations` if it is still open). One PR for all of Part A. Commit and push only after the Owner says to.
- Dependencies are installed with `npm install --save-exact` at the latest stable version on the day; no `^` or `~`. No `npx` installers (the shadcn CLI included): copy the shadcn/ui component source by hand (MIT) and record it in `THIRD_PARTY_NOTICES.md` through `npm run licenses`.
- CSP, exactly: `default-src 'none'; script-src 'self'; style-src 'self'; style-src-attr 'none'; img-src 'self'; font-src 'self'; connect-src 'self'; worker-src 'self'; manifest-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'` plus `frame-ancestors 'none'` in the header. Never `unsafe-inline`, `unsafe-eval` or any external origin.
- Distribution file names (flat directory, characters `[A-Za-z0-9._-]`, ≤ 96 chars): `index.html`, `sw.js`, `manifest.webmanifest`, exactly one `app.<hash>.js`, exactly one `app.<hash>.css`, zero or more `chunk-<hash>.js`, `font-<hash>.woff2`, `rolvya-<name>.<hash>.svg`, `locale-<xx>.<12 hex>.json`. 5 to 128 files.
- Size limits: `app.*.js` 1 MiB, `chunk-*.js` 1 MiB, `app.*.css` 512 KiB, `font-*.woff2` 256 KiB (others unchanged). Measured budget: entry JS + CSS ≤ 300 KiB gzip, each chunk ≤ 200 KiB gzip.
- Exactly five sections, slugs from `SECTIONS` in `src/api/model.ts`: `projects`, `execution`, `costs-approvals`, `connections`, `results-activity`.
- Honesty rule: a control without a controller endpoint shows "not provided by this controller yet" and is disabled; nothing is drawn as working. No AI "insight" cards; the highlight card shows only a real pending item.
- No internals in UI copy (no "SQLite", "Axum", etc.). Every new message key exists in `src/i18n/en.ts` and in `src/i18n/catalogs/{tr,de,es,ja}.json`.
- Logo (Owner-approved 2026-12-07): sidebar shows the horizontal lockup (reversed lockup in dark theme); collapsed sidebar shows the light app-icon tile. Files byte-identical to `assets/brand/`. The logo is never animated, recolored or inlined.
- Accessibility: WCAG 2.2 AA, keyboard reachability, visible focus, `prefers-reduced-motion` and the in-app motion preference honored, every chart has a text table equivalent. Light and dark themes; System/Light/Dark preference kept (`rolvya.v2.theme` storage key unchanged).
- Browser targets: Chrome 120, Firefox 120, Safari 17.4.
- Local checks per task: targeted tests, `npm run lint`, `npm run typecheck`; Rust tasks also `cargo fmt --check` and `cargo clippy -p <crate> --all-targets -- -D warnings`. Full gate runs in CI.

## Review Focus

1. **Reloading a deep link served by the controller** (`/p/prj_atlas/execution?task=A`): the SPA fallback returns `index.html` with the CSP header, and a project the user cannot read shows the denied state, never another project's data. Test: Task 1 (`spa_fallback_*`) and Task 14 (`deep link reload`).
2. **Stale chunk after a deploy:** a lazy chunk 404s because the server now has a new build. Expected: the "new version available" banner with Reload, not a blank screen. Test: Task 6 (`chunk load failure shows reload banner`).
3. **Old bookmarks** (`#/execution/prj_atlas?task=A`, `#/account/security`) land on the same view. Test: Task 6 (`legacyHashTarget`).
4. **Missing data:** `finance: null`, `capabilities.finance=false`, empty `tasks`, `available: null`. Cards show an honest empty or unknown state, never `0` or `$0.00`. Tests: Tasks 9 and 11.
5. **A library setting a `style` attribute** (Radix, cmdk, visx, motion) under `style-src-attr 'none'`. Expected: zero CSP violations in every flow. Test: Task 14 (`no CSP violations across all sections and dialogs`).

---

### Task 1: Controller serves the code-split distribution (ADR 0051)

**Files:**
- Create: `docs/decisions/0051-v3-panel-stack-and-code-split-distribution.md`
- Modify: `docs/decisions/README.md`, `docs/decisions/0043-single-bundle-browser-platform-and-ux-boundary.md` (status line: single-JS rule superseded by 0051), `docs/decisions/0049-v2-panel-visual-direction.md` (status line: visual direction superseded by 0051), `docs/architecture/web-platform-artifact-and-capability-contract.md` (implemented distribution section), `AGENTS.md` (the frontend rule that says "exactly one minified application JS")
- Modify: `crates/persistence-sqlite/src/controller_keys/human_auth/sessions/https/assets.rs`
- Modify: `crates/persistence-sqlite/src/controller_keys/human_auth/sessions/https/routes.rs:182`
- Modify: `crates/persistence-sqlite/src/controller_keys/operations/service.rs:509` (`asset_digest`)
- Modify: `apps/release/src/manifest.rs` (`web_asset`, `web_complete`)
- Test: `crates/persistence-sqlite/src/controller_keys/human_auth/sessions/https/tests.rs`, `crates/persistence-sqlite/src/controller_keys/operations/tests.rs`, `apps/release/src/manifest.rs` tests

**Interfaces:**
- Produces: `asset_kind(name: &str) -> Option<(&'static str, u64)>` accepting the Global Constraints names; `pub(super) fn shell_route(path: &str) -> bool`; `BrowserAssets::response(&self, path)` returns `index.html` for shell routes; `web_asset(name) -> bool` and `web_complete(paths) -> bool` mirror `asset_kind`.

- [ ] **Step 1: Write ADR 0051.** Record decisions O1, O2 and the logo placement from the spec, the stack table, the distribution names, the CSP, and what stays from ADR 0043 (React Flow, separate hierarchy, strict CSP, WCAG, separate `sw.js`) and from ADR 0048 (Elements-first, motion rules). Status "Approved 2026-12-07; implementation in progress". Update the README index, the superseded status lines in 0043 and 0049, the artifact contract and the `AGENTS.md` frontend rule.

- [ ] **Step 2: Write failing Rust tests** in `https/tests.rs`. Change the `write_shell` helper so that it emits `app.abcdefgh.css`, a `<link rel="stylesheet" href="/app.abcdefgh.css" integrity="sha384-…">` and the new CSP. Then add:
  - `distribution_serves_chunks_css_and_fonts`: `/chunk-Ab_9-xyz.js` returns `application/javascript; charset=utf-8`, `/app.abcdefgh.css` returns `text/css; charset=utf-8` and `/font-abcdefgh.woff2` returns `font/woff2`. All three are served with `public, max-age=31536000, immutable`.
  - `distribution_requires_one_stylesheet_with_integrity`: loading fails with no CSS, with two CSS files, and with a wrong CSS integrity.
  - `distribution_rejects_weak_style_policy`: loading fails when the CSP lacks `style-src 'self'` or when it contains `unsafe-inline`.
  - `spa_fallback_serves_shell_for_route_paths`: `/p/prj_atlas/execution`, `/account/security` and `/settings/workspace` return the `index.html` bytes with `max-age=0, must-revalidate` and a CSP header.
  - `spa_fallback_never_masks_files_or_api`: `/missing.js`, `/chunk-zzz.js`, `/api/control/v1/x`, `/a/../b`, `/%2e%2e/x` and a path of 300 characters all return `None`.
  - Extend `distribution_serves_brand_images_and_catalogs_and_rejects_anything_else`: `chunk.js`, `app.css.map` and `font.ttf` are rejected.

- [ ] **Step 3: Run the tests and confirm they fail.** Run: `cargo test -p rolvya-persistence-sqlite distribution_ spa_fallback_`. Expected: FAIL (names unknown / CSS requirement missing).

- [ ] **Step 4: Implement the asset changes in `assets.rs`.**
  - `asset_kind` accepts the new name classes with their limits.
  - Raise `MAX_FILES` to 128.
  - Accept exactly one `app.*.css` and verify its SRI the same way as the JS.
  - Require `style-src 'self'` and `font-src 'self'` in the CSP.
  - `immutable()` also covers `/chunk-` and `/font-`.
  - `shell_route(path)` is true only when all of these hold: the path starts with `/`, is at most 256 bytes, does not start with `/api/`, every byte is in `[A-Za-z0-9/_-]`, the path has no `..` segment, and the last segment has no `.`.
  - `response()` falls back to `/index.html` when `shell_route` is true.
  - Query strings are already stripped before `response`. Confirm this in `routes.rs:182`.

- [ ] **Step 5: Update the operations digest and the release manifest.** `asset_digest` accepts 5 to 128 entries and the per-file limit is the `asset_kind` limit. In `apps/release/src/manifest.rs`, `web_asset` mirrors the new names and `web_complete` requires 5 to 128 files with exactly one `app.*.js` and one `app.*.css`. Add these tests:
  - `asset_digest_pins_chunks_css_and_fonts` in `operations/tests.rs`.
  - `web_asset_accepts_code_split_names` in `manifest.rs`.

- [ ] **Step 6: Run the tests and confirm they pass.** Run: `cargo test -p rolvya-persistence-sqlite distribution_ spa_fallback_ asset_digest_` and `cargo test -p rolvya-release web_`. Expected: PASS. Also run `cargo fmt --check` and `cargo clippy -p rolvya-persistence-sqlite -p rolvya-release --all-targets -- -D warnings`.

- [ ] **Step 7: Commit** with the message `feat(controller): serve the code-split v3 browser distribution (ADR 0051)`.

### Task 2: Build pipeline (Tailwind, code splitting, fonts, distribution verifier)

**Files:**
- Modify: `apps/web/package.json`, `apps/web/package-lock.json`, `apps/web/vite.config.ts`, `apps/web/index.html`, `apps/web/src/main.tsx`, `apps/web/src/env.d.ts`, `apps/web/public/sw.js`, `apps/web/scripts/verify-dist.mjs`, `apps/web/scripts/verify-dist.test.mjs`, `apps/web/scripts/build-modules.mjs`, `apps/web/scripts/sw.test.mjs`, `apps/web/scripts/measure.mjs`, `apps/web/THIRD_PARTY_NOTICES.md`
- Create: `apps/web/src/styles/index.css` (Tailwind entry: `@import "tailwindcss"`, fonts, `@import "@xyflow/react/dist/style.css" layer(vendor)`, `@import "./tokens.css"`, and temporarily `@import "./app.css"` so the old screens keep rendering until Task 14)
- Delete: `apps/web/src/platform/styles.ts`

**Interfaces:**
- Produces: the distribution described in Global Constraints. `src/main.tsx` imports `./styles/index.css`. `__LOCALE_FILES__`, `__DEMO__` and `__BUILD_ID__` (value `"web-v3"`) are unchanged in meaning. `.artifacts/bundle-<mode>.json` gains `files: {name, sha256}[]` and keeps `packages`.

- [ ] **Step 1: Install the stack** (exact versions): `tailwindcss @tailwindcss/vite radix-ui class-variance-authority tailwind-merge clsx @tanstack/react-router @tanstack/react-query @tanstack/react-table @tanstack/react-virtual @visx/scale @visx/shape @visx/pattern @visx/group @visx/axis @visx/tooltip motion lucide-react cmdk react-hook-form zod @hookform/resolvers @fontsource-variable/inter @fontsource/ibm-plex-mono`; dev: `babel-plugin-react-compiler`.

- [ ] **Step 2: Write the failing verifier tests** in `scripts/verify-dist.test.mjs`. They run against temporary distributions:
  - `accepts entry, chunks, one stylesheet and fonts`.
  - `rejects a second stylesheet`, `rejects a source map`, `rejects an external URL in JS or CSS` (`https://`, `//cdn`).
  - `rejects inline <script> or <style> and style attributes in index.html`.
  - `rejects a chunk not reachable from the entry`: every `chunk-*.js` must be referenced by the entry or by another chunk.
  - `rejects eval or new Function in any chunk`.
  - `requires integrity on the entry script and the stylesheet link`.
  - `requires the exact CSP string from Global Constraints`.
  - The existing brand, catalog, manifest and favicon checks stay as they are.

- [ ] **Step 3: Run the tests and confirm they fail.** Run: `node --test --test-isolation=none scripts/verify-dist.test.mjs`. Expected: FAIL.

- [ ] **Step 4: Rewrite the build in `vite.config.ts`.**
  - Plugins: `react({ babel: { plugins: ["babel-plugin-react-compiler"] } })`, `tailwindcss()` and the `policy` plugin.
  - Remove the `virtual:rolvya-styles` module and the lightningcss transform.
  - Output names: `entryFileNames: "app.[hash].js"`, `chunkFileNames: "chunk-[hash].js"`.
  - `assetFileNames`: `.css` becomes `app.[hash][extname]`, `.woff2` becomes `font-[hash][extname]`, and everything else keeps `[name].[hash][extname]`.
  - Set `cssCodeSplit: false`, remove `codeSplitting: false` and keep `modulePreload: false`.
  - In `generateBundle`: drop the single-chunk throw; add SRI to the entry `<script>` and to the stylesheet `<link>`; compute `renderedPackages` over all chunks.
  - Replace the CSP constant with the Global Constraints string.
  - `index.html`: `<meta name="theme-color">` gets the light page background from the tokens (Task 3).
  - Fonts: import only `@fontsource-variable/inter/latin-wght.css`, `latin-ext-wght.css` and `@fontsource/ibm-plex-mono/latin-400.css`, `latin-500.css`.

- [ ] **Step 5: Update `sw.js` and its tests.** The `__SHELL_PATHS__` list contains `/`, `/index.html`, the entry, the stylesheet, the fonts, `/manifest.webmanifest`, the brand SVGs and the catalogs. It does not contain the chunks; chunk precaching is the follow-up decided in O2. Add a navigation fallback: an offline navigation to a shell route returns the cached `/index.html`. Add `shell list includes stylesheet and fonts` to `scripts/sw.test.mjs`.

- [ ] **Step 6: Update `measure.mjs`.** It measures the entry JS + CSS and each chunk, gzip and brotli, and fails above the Global Constraints budgets.

- [ ] **Step 7: Verify the build.** Run: `npm --prefix apps/web run build && npm --prefix apps/web run verify:dist && node --test --test-isolation=none apps/web/scripts/*.test.mjs`. Expected: PASS. The panel still renders with its old look, because `app.css` is now imported as plain CSS inside `index.css` until Task 14 deletes it.

- [ ] **Step 8: Commit** with the message `build(web): Tailwind v4, code splitting, self-hosted fonts and the v3 distribution verifier`.

### Task 3: Design tokens and shared Elements

**Files:**
- Create: `apps/web/src/styles/tokens.css`, `apps/web/src/lib/cn.ts`
- Create (shadcn source adapted by hand, one file each): `apps/web/src/components/ui/{button,card,status-chip,delta-chip,kpi,dropdown-menu,popover,dialog,sheet,tooltip,tabs,segmented,table,command,field,avatar,separator,skeleton,notice,empty-state,needs-you,highlight-card,page-header,pagination}.tsx`
- Test: `apps/web/src/components/ui/ui.test.tsx`

**Interfaces:**
- Produces:
  - `cn(...inputs: ClassValue[]): string`
  - `type Tone = "critical" | "risk" | "below" | "primary" | "ok" | "neutral"`
  - `Button` with `variant: "primary" | "secondary" | "ghost" | "danger"` and `size: "sm" | "md" | "icon"`, `asChild?`, `disabledReason?: string`. A disabled button with a reason exposes that reason through `aria-describedby` and a tooltip.
  - `Card`, `CardHeader`, `CardTitle`, `CardDescription`, `CardAction`, `CardContent`
  - `StatusChip({ tone: Tone, children })`
  - `DeltaChip({ direction: "up" | "down", good: boolean, children })`
  - `Kpi({ value: string, unit?: string, delta?: ReactNode, caption?: string })`
  - `Segmented<T extends string>({ value: T, options: { value: T; label: string }[], onChange, label })`
  - `FloatingField` (the floating-label text input; keeps its current behaviour)
  - `NeedsYouList({ items: NeedsYouItem[], emptyLabel: string })`, where `NeedsYouItem = { id: string; tone: Tone; icon: LucideIcon; title: string; detail: string; to: string }`
  - `HighlightCard({ chip: string, counter?: string, value: string, title: string, body: string, action: { label: string; to: string } })`
  - `PageHeader({ title: string, breadcrumb?: { label: string; to?: string }[], status?: ReactNode, meta?: string, actions?: ReactNode })`
  - `Pagination({ page: number, pages: number, onPage })`
  - `Notice`, `EmptyState`, `Skeleton` with the same props as today's `src/ui/kit.tsx`.

- [ ] **Step 1: Write the failing tests** in `ui.test.tsx`:
  - `disabled button announces its reason`: `getByRole("button", { name: "Approve" })` has the accessible description "Needs the project Owner".
  - `status chip renders tone dot and text`: the chip has a `data-tone="critical"` attribute and the text "Critical".
  - `delta chip names direction for screen readers`: the accessible text contains "down".
  - `segmented is a radiogroup with arrow-key movement`.
  - `needs-you item is a link to its target`.
  - `page header renders breadcrumb as navigation named Breadcrumb`.
  - `highlight card renders exactly one action link`.

- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/components/ui`. Expected: FAIL.

- [ ] **Step 3: Write `tokens.css`** as Tailwind `@theme` variables plus `[data-theme="dark"]` overrides.
  - Page background: light grey. App surface radius `28px`, card radius `20px`, 1px light borders.
  - Fonts: `--font-sans` is Inter Variable, `--font-mono` is IBM Plex Mono.
  - Type scale: title `48px/1.05` weight 400, KPI `72px/1` weight 300, card title `20px` weight 500.
  - Colours: `--color-tone-critical` (pink), `-risk` (orange), `-below` (light blue), `-primary` (blue), `-ok` (green), `-neutral` (grey), plus an orange brand accent.
  - Values are tuned against the reference images. Check each pair with the dataviz contrast validator: text ≥ 4.5:1, marks ≥ 3:1 on the card background, in both themes.
  - Motion tokens: one duration scale and one easing. Durations are `0ms` under `[data-motion="reduced"]` and under `prefers-reduced-motion`.

- [ ] **Step 4: Implement the Elements** with Radix primitives and `cva` variants. Sheet, dialog and popover enter/exit transitions use `motion` with the motion tokens. Use Lucide icons from `lucide-react`. Do not use any `style={}` prop except where Radix positioning requires it, which is set through the CSSOM.

- [ ] **Step 5: Run the tests and confirm they pass.** Run the same command as Step 2. Expected: PASS. Also run `npm --prefix apps/web run lint && npm --prefix apps/web run typecheck`.

- [ ] **Step 6: Commit** with the message `feat(web): v3 design tokens and shared Elements`.

### Task 4: Chart kit

**Files:**
- Create: `apps/web/src/components/charts/{patterns,hatched-bars,waterfall,dot-strip,step-line,chart-table}.tsx`
- Test: `apps/web/src/components/charts/charts.test.tsx`

**Interfaces:**
- Produces:
  - `HatchPatterns()`: SVG `<defs>` with one stripe pattern per `Tone`, ids `hatch-<tone>`.
  - `HatchedBars({ data: { key: string; label: string; value: number; tone: Tone }[], highlightLast?: boolean, format: (n: number) => string, label: string })`
  - `type WaterfallStep = { key: string; label: string; value: number; kind: "start" | "delta" | "end" }`; `Waterfall({ steps: WaterfallStep[], format, label })`
  - `type DotStripPoint = { id: string; value: number; tone: Tone; label: string; to?: string }`; `DotStrip({ points: DotStripPoint[], domain: [number, number], format, legend: { tone: Tone; label: string }[], label })`
  - `StepLine({ points: { x: Date; y: number }[], annotations?: { x: Date; text: string }[], format, label })`
  - `ChartTable({ caption: string, columns: string[], rows: string[][] })`: a visually hidden table. Every chart renders one.

- [ ] **Step 1: Write the failing tests:**
  - `every chart exposes a table equivalent with the same values`: `HatchedBars` with 3 items renders a table with 3 rows containing the formatted values.
  - `last bar uses solid fill when highlightLast`: the last `rect` has `fill="var(--color-tone-primary)"` and the others have `url(#hatch-primary)`.
  - `waterfall steps descend from start to end`: for steps `100, -30, -20, end` the end bar's value is 50.
  - `dot strip legend counts points per tone`: 2 critical and 3 ok points produce legend text "Critical 2" and "On target 3".
  - `dot strip point with a target is keyboard focusable and links`.
  - `step line renders nothing but an empty state for fewer than 2 points`.

- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/components/charts`. Expected: FAIL.

- [ ] **Step 3: Implement the charts** with visx scales, shapes and patterns.
  - `DotStrip` stacks points that share a bin vertically. The bin width equals the dot diameter, like the reference jobs chart.
  - Tooltips use `@visx/tooltip` as a pill like the reference: identifier | value | label.
  - Charts are responsive through a `ResizeObserver` hook.

- [ ] **Step 4: Run the tests and confirm they pass.** Expected: PASS.

- [ ] **Step 5: Commit** with the message `feat(web): visx chart kit with hatched marks and table equivalents`.

### Task 5: Data layer on TanStack Query

**Files:**
- Create: `apps/web/src/data/query.ts`
- Modify: `apps/web/src/app/useProjectData.ts`
- Test: `apps/web/src/data/query.test.tsx`

**Interfaces:**
- Consumes: `ReadSource`, `Snapshot`, `ProjectSummary`, `streamProject` and `coalesceInvalidations` (unchanged, in `src/api/`).
- Produces:
  - `queryClient: QueryClient`
  - `projectsKey = ["projects"] as const`
  - `snapshotKey(project: string) = ["snapshot", project] as const`
  - `useProjectData(source, requested, onDefault)`: **same signature and same returned keys as today.** Projects and snapshot now come from `useQuery`, SSE invalidations call `queryClient.invalidateQueries({ queryKey: snapshotKey(project) })`, and paging keeps its current merge logic.

- [ ] **Step 1: Write the failing tests:**
  - `switching sections does not refetch a fresh snapshot`: `source.snapshot` is called once across two renders with the same project within `staleTime`.
  - `an SSE invalidation refetches the snapshot`.
  - `a denial clears the snapshot and the project list`: the source rejects with `ReadError` kind `denied`, then `snapshot` is `null` and `projects` is `[]`.
  - `noProjects is true only for an empty successful list`.

- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/data`. Expected: FAIL.

- [ ] **Step 3: Implement the port.**
  - Query settings: `staleTime` 15 s, `retry` 0 for denials and 2 otherwise, `refetchOnWindowFocus: true`.
  - The `planScope`, `availability` and `toast` semantics stay as they are.

- [ ] **Step 4: Run the tests and confirm they pass.** Also run the existing `src/api/*.test.ts` files. Expected: PASS.

- [ ] **Step 5: Commit** with the message `refactor(web): project data on TanStack Query with SSE invalidation`.

### Task 6: Router

**Files:**
- Create: `apps/web/src/router.tsx`
- Modify: `apps/web/src/app/route.ts` (keep `parseRoute`; add `legacyHashTarget`), `apps/web/src/app/App.tsx` (render `RouterProvider` inside `LocaleProvider`, `SessionGate` and `QueryClientProvider`)
- Test: `apps/web/src/router.test.tsx`, `apps/web/src/app/route.test.ts`

**Interfaces:**
- Produces:
  - `createAppRouter(source: ReadSource): Router`
  - Routes:
    - `/` redirects to `/p/<default>/projects` when a default project exists, and otherwise shows the no-projects state.
    - `/p/$project/projects` with search `{ tab?: "overview" | "plan" }`.
    - `/p/$project/execution` with search `{ task?: string }`.
    - `/p/$project/costs-approvals`.
    - `/p/$project/connections`.
    - `/p/$project/results-activity` with search `{ task?: string; kind?: Activity["kind"] }`.
    - `/account/$tab` where `$tab` is one of `profile | security | sessions | display`.
    - `/settings/workspace`.
  - Search params are validated with `zod`. Identifiers are checked with `isId`, and an invalid value is dropped.
  - Each section's component is lazy (`lazyRouteComponent`).
  - `legacyHashTarget(hash: string): string | null` maps the old `#/…` URLs to the new paths.
  - Root `errorComponent`: a chunk-load failure shows the reload banner; any other error shows `Notice`.

- [ ] **Step 1: Write the failing tests:**
  - `legacyHashTarget`:
    - `#/execution/prj_atlas?task=A` maps to `/p/prj_atlas/execution?task=A`;
    - `#/account/security` maps to `/account/security`;
    - `#/bogus` maps to `/`;
    - an empty string maps to `null`.
  - `invalid task id in search is dropped`.
  - `unknown section path renders not-found within the shell`.
  - `chunk load failure shows reload banner`: a lazy import rejects with `TypeError("Failed to fetch dynamically imported module")`, and the UI shows the reload button.

- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/router.test.tsx src/app/route.test.ts`. Expected: FAIL.

- [ ] **Step 3: Implement the router.**
  - Use code-based routes with browser history.
  - On boot, when `location.hash` gives a target, call `history.replaceState` to that target before the router starts.
  - The section components are temporary placeholders until Tasks 9 to 13. Each placeholder renders the old section component, so the panel keeps working.

- [ ] **Step 4: Run the tests and confirm they pass.** Expected: PASS.

- [ ] **Step 5: Commit** with the message `feat(web): TanStack Router with typed routes, lazy sections and legacy hash redirects`.

### Task 7: App shell (sidebar, header, command palette, settings)

**Files:**
- Create: `apps/web/src/shell/{AppShell,Sidebar,WorkspaceSwitcher,ProjectSwitcher,UserCard,CommandPalette,HelpDialog,NotificationsButton}.tsx`
- Modify: `apps/web/src/shell/Settings.tsx` (restyle; same preferences), `apps/web/src/i18n/en.ts`, `apps/web/src/i18n/catalogs/*.json`
- Delete: `apps/web/src/shell/Workspace.tsx` (the old top-bar shell), `apps/web/src/shell/ProjectMenu.tsx` (folded into `ProjectSwitcher`)
- Test: `apps/web/src/shell/shell.test.tsx`

**Interfaces:**
- Consumes: `useProjectData`, `Preferences`, `humanSession`, the Elements from Task 3 and the routes from Task 6.
- Produces: `AppShell({ children })`, which is the root layout of every authenticated route. It has the following parts:
  - **Sidebar (~240px)**, landmark `navigation` named "Sections", containing in order:
    - the brand lockup (the tile when collapsed);
    - the collapse toggle, persisted in `rolvya.v3.sidebar`;
    - `WorkspaceSwitcher`, which in Part A shows the label "Workspace" with a popover saying workspaces are not provided by this controller yet;
    - `ProjectSwitcher`, listing authorized projects with search;
    - the `⌘K` search field;
    - the five section links;
    - a separator;
    - `NotificationsButton`, which has no count and opens a popover with the honest notice;
    - Settings (opens the display settings popover);
    - Help (opens `HelpDialog` with the keyboard shortcuts);
    - `UserCard`: display name, the project role of the current project and the menu with Account, Sign out and Sign out everywhere.
  - **Mobile:** below `768px` the sidebar becomes a `Sheet` opened from a top bar.
  - **CommandPalette:** opened with `⌘K` or `Ctrl+K`. Commands: go to each section, switch project, open account, set theme.

- [ ] **Step 1: Write the failing tests:**
  - `sidebar lists exactly five section links with aria-current on the active one`.
  - `collapsed sidebar shows the app-icon tile and keeps link names accessible`.
  - `⌘K opens the palette and Enter on "Execution" navigates to /p/<project>/execution`.
  - `workspace switcher states that workspaces are not provided yet`.
  - `notifications shows no count and an honest notice`.
  - `user card shows the role for the current project`.
  - `below 768px a menu button opens the sidebar sheet and Escape closes it, returning focus`.

- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/shell/shell.test.tsx`. Expected: FAIL.

- [ ] **Step 3: Implement the shell.**
  - Brand: use the existing brand file URLs (the same imports the current top bar uses for the lockup and for the app-icon tile).
  - Add new i18n keys under `shell.*` to `en.ts` and translate them in all four catalogs.

- [ ] **Step 4: Run the tests and confirm they pass.** Also run `src/i18n/locale.test.ts`. Expected: PASS.

- [ ] **Step 5: Commit** with the message `feat(web): v3 sidebar shell, switchers, command palette and help`.

### Task 8: Sign-in and Account restyle

**Files:**
- Modify: `apps/web/src/shell/SignIn.tsx`, `apps/web/src/shell/Account.tsx`
- Test: `apps/web/src/shell/SignIn.test.tsx` (existing; update selectors only)

**Interfaces:**
- Consumes: `FloatingField`, `Button`, `Card`, `Notice`, `PageHeader`, `Segmented`.
- Produces: no new exports. Behaviour is unchanged: password, email link or code, TOTP, recovery code, enumeration-safe reset. Account tabs become `/account/$tab` routes.

- [ ] **Step 1: Update the tests first.** Query by role and name, not by `rv-` class. Add `account tabs are links to /account/<tab>`.
- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/shell/SignIn.test.tsx`. Expected: FAIL on the new account test.
- [ ] **Step 3: Restyle both screens** with Elements only, and forms with `react-hook-form` + `zod`. Sign-in is a centred card on the page background with the horizontal lockup above it (placement unchanged from ADR 0049).
- [ ] **Step 4: Run the tests and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit** with the message `feat(web): v3 sign-in and account pages`.

### Task 9: Projects section

**Files:**
- Create: `apps/web/src/sections/projects/{ProjectsPage,Overview,PlanTab,needs-you}.ts(x)`
- Modify: `apps/web/src/sections/graph.tsx`, `apps/web/src/features/conversations.tsx`, `apps/web/src/features/plan-activation.tsx` (restyle only)
- Delete: `apps/web/src/sections/Projects.tsx`
- Test: `apps/web/src/sections/projects/projects.test.tsx`

**Interfaces:**
- Consumes: `Snapshot`, `HighlightCard`, `NeedsYouList`, `Kpi`, `HatchedBars`, `PageHeader`.
- Produces: `needsYou(snapshot: Snapshot, project: string): NeedsYouItem[]`. It returns, in order:
  1. pending budget approvals (`finance.approvals`), tone `risk`, linking to `/p/<project>/costs-approvals`;
  2. blocked leaf tasks, tone `critical`, linking to `/p/<project>/execution?task=<id>`;
  3. attempts in heartbeat-lost state, tone `critical`.

**Layout:**
- `PageHeader` with the project name and a meta line: repository, role and plan version.
- Tabs: Overview and Plan (search param `tab`).
- Overview:
  - a KPI card with the budget headroom (`finance.available`, formatted with `formatMoney`), showing "Unknown" when `null`;
  - a task progress card with `HatchedBars`, one bar per status that has at least one leaf, plus the verified/total line;
  - `HighlightCard`, only when `needsYou` contains at least one approval, with the counter "1 of N";
  - the `NeedsYouList`.
- Plan: the React Flow DAG, the accessible hierarchy tab and plan conversations, restyled with tokens.

- [ ] **Step 1: Write the failing tests:**
  - `needsYou orders approvals before blocked tasks`.
  - `headroom shows Unknown when finance is null, never 0`.
  - `highlight card absent when nothing waits`.
  - `plan tab keeps the accessible task hierarchy`: `getByRole("tree")`.
- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/sections/projects`. Expected: FAIL.
- [ ] **Step 3: Implement.** Wire the route from Task 6 to `ProjectsPage`.
- [ ] **Step 4: Run the tests and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit** with the message `feat(web): v3 Projects overview and plan tab`.

### Task 10: Execution section

**Files:**
- Create: `apps/web/src/sections/execution/{ExecutionPage,TaskTable,TaskSheet,attempt-points}.ts(x)`
- Modify: `apps/web/src/sections/machine.tsx`, `apps/web/src/sections/execution-model.ts` (restyle only)
- Delete: `apps/web/src/sections/Execution.tsx`
- Test: `apps/web/src/sections/execution/execution.test.tsx`

**Interfaces:**
- Consumes: `DotStrip`, `StatusChip`, TanStack Table + Virtual, `Pagination`, `Sheet`.
- Produces:
  - `attemptPoints(snapshot: Snapshot, now: number): DotStripPoint[]`. The value is the elapsed minutes (`ended ?? now` minus `started`); attempts without `started` are excluded. Tone by state: `heartbeat_lost`, `fenced`, `terminated` map to `critical`; `blocked` and `verifying` map to `risk`; `running` and `admitted` map to `primary`; `accepted` maps to `ok`; others map to `neutral`.
  - `taskRows(snapshot): TaskRow[]`, sorted blocked, failed, running, others, verified, then by title.

**Layout:**
- `PageHeader` titled "Execution".
- The dot-strip card "Attempts by elapsed time".
- A table card "Needs attention first":
  - two-line rows (task title over task id and kind);
  - columns: status chip, model · effort, attempts, main issue (first blocker or phase);
  - search and pagination (20 per page);
  - "Show older" for server paging, unchanged.
- Row click or `?task=` opens `TaskSheet`, which holds the attempt state machine.

- [ ] **Step 1: Write the failing tests:**
  - `attemptPoints excludes unstarted attempts and maps tones`.
  - `taskRows puts blocked first`.
  - `?task=A opens the sheet focused on task A; closing removes the param`.
  - `table search filters by title and id`.
- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/sections/execution`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit** with the message `feat(web): v3 Execution attempts strip, task table and task sheet`.

### Task 11: Costs & Approvals section

**Files:**
- Create: `apps/web/src/sections/costs/{CostsPage,budget-steps,ApprovalDialog}.ts(x)`
- Modify: `apps/web/src/features/exact-action.tsx` (restyle; logic unchanged)
- Delete: `apps/web/src/sections/Costs.tsx`
- Test: `apps/web/src/sections/costs/costs.test.tsx`

**Interfaces:**
- Consumes: `Finance`, `Waterfall`, `HatchedBars`, `Kpi`, `NeedsYouList`, `Dialog`, `useExactAction`.
- Produces: `budgetSteps(f: Finance): WaterfallStep[] | null`.
  - The steps are, in order: ceiling (start), settled, reserved, provisional, available (end).
  - It returns `null` when `available` is `null` or when `unknownLiabilities > 0`. In that case the page shows the known values as rows and a `Notice` saying that the remaining headroom cannot be computed.

**Layout:**
- `PageHeader` titled "Costs & Approvals", with status chips for paused, over ceiling and recovery required.
- A headroom KPI card.
- A waterfall card titled "Where the budget went".
- A categories card with `HatchedBars`.
- A forecast card listing the optimistic, expected and pessimistic values, each labelled.
- An approvals card listing the pending requests. Opening one shows `ApprovalDialog` with the exact new total, the impact checks and the step-up flow.
- Approve is disabled with its reason when `capabilities.budgetIncrease` is false or when the role is not `owner`.

- [ ] **Step 1: Write the failing tests:**
  - `budgetSteps returns null with unknown liabilities`.
  - `waterfall end equals available`.
  - `approve disabled for editor with reason`.
  - `dismiss never approves`: the dialog's Cancel button leaves the exact-action state idle.
  - `forecast shows three labelled values, never one merged number`.
- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/sections/costs`. Expected: FAIL.
- [ ] **Step 3: Implement.** Keep the existing exact-action tests passing unchanged.
- [ ] **Step 4: Run the tests and confirm they pass.** Run the command from Step 2 and also `src/features`. Expected: PASS.
- [ ] **Step 5: Commit** with the message `feat(web): v3 Costs & Approvals with budget waterfall and approval dialog`.

### Task 12: Connections section

**Files:**
- Create: `apps/web/src/sections/connections/{ConnectionsPage,ConnectionSheet}.tsx`
- Delete: `apps/web/src/sections/Connections.tsx`
- Test: `apps/web/src/sections/connections/connections.test.tsx`

**Interfaces:**
- Consumes: `Connection[]`, `StatusChip`, `Card`, `Sheet`.

**Layout:**
- `PageHeader` titled "Connections".
- Cards are grouped by `mode`: Repository, Model access, Infrastructure.
- Each card shows the provider icon, the label, the account in monospace, a status chip and "verified until".
- Clicking a card opens a sheet with the scope, the models, the version, the reason, and the allowed and denied permissions.
- Every change action is disabled with the reason "not provided by this controller yet".

- [ ] **Step 1: Write the failing tests:**
  - `groups connections by mode`.
  - `revoked connection shows critical chip`.
  - `change actions are disabled with reason`.
- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/sections/connections`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit** with the message `feat(web): v3 Connections cards and detail sheet`.

### Task 13: Results & Activity section

**Files:**
- Create: `apps/web/src/sections/results/{ResultsPage,ResultsTable,ProvenanceSheet,ActivityFeed,verified-series}.ts(x)`
- Delete: `apps/web/src/sections/Results.tsx`
- Test: `apps/web/src/sections/results/results.test.tsx`

**Interfaces:**
- Consumes: `Result[]`, `Activity[]`, `StepLine`, `Segmented`, TanStack Table.
- Produces: `verifiedSeries(results: Result[]): { x: Date; y: number }[]`. It returns the cumulative count of results with `verification === "passed"`, per UTC day, sorted by day.

**Layout:**
- `PageHeader` titled "Results & Activity".
- A step-line card "Verified results over time", hidden below 2 points.
- A results table:
  - two-line rows (task over attempt);
  - a verification chip;
  - the published state;
  - the ref in monospace;
  - a row opens `ProvenanceSheet` with the five-step chain.
- An activity feed:
  - ordered by ledger sequence;
  - a kind `Segmented` filter in the `kind` search param;
  - a task filter in the `task` param;
  - "Show older" paging, unchanged.
- Failed output stays marked unverified.

- [ ] **Step 1: Write the failing tests:**
  - `verifiedSeries counts only passed results cumulatively`.
  - `kind filter persists in URL`.
  - `failed result is labelled unverified and has no published ref link`.
- [ ] **Step 2: Run the tests and confirm they fail.** Run: `npx --prefix apps/web vitest run src/sections/results`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit** with the message `feat(web): v3 Results & Activity with provenance sheet and feed`.

### Task 14: Workspace settings placeholder, cleanup, browser suite and docs

**Files:**
- Create: `apps/web/src/settings/WorkspaceSettings.tsx`
- Delete: `apps/web/src/styles/app.css`, `apps/web/src/ui/kit.tsx`, any `rv-*` class left in `src/`
- Modify: `apps/web/tests/{panel,csp,pwa,controller}.spec.ts`, `apps/web/tests/support.ts`, `apps/web/src/testing/demo.ts` (only if the screens need extra demo fields; keep it valid against `parseSnapshot`)
- Modify: `docs/project/status.md`, `docs/development/connected-control-panel.md`, `docs/product/connected-control-design-system.md` (pointer to ADR 0051 tokens), `docs/README.md` (link the spec and the plan)
- Test: the Playwright specs above

**Interfaces:**
- Consumes: everything above.
- Produces: `/settings/workspace` renders `PageHeader` "Workspace" and the General, Members and Invitations cards. Each card holds `EmptyState` with the text "Workspaces are not provided by this controller yet". Part B replaces this page.

- [ ] **Step 1: Update the Playwright specs:**
  - `no CSP violations across all sections and dialogs`: visit all five sections, open the palette, a sheet, the approval dialog, settings and the account pages. Check that the violations array is `[]`.
  - `no element has a style attribute set by markup`: `document.querySelectorAll("[style]")` only finds elements styled through the CSSOM. Assert there were no violations, not that the count is zero.
  - `deep link reload`: run against the controller fixture in `controller.spec.ts`. `page.goto("/p/<project>/execution?task=<id>")` followed by a reload shows the task sheet.
  - `axe has no serious or critical violations` on every section, in light and dark themes, at 1280 and 375 widths.
  - `German and Japanese layouts do not overflow the sidebar or header`.
  - `reduced motion disables transitions`.
  - `offline navigation returns the cached shell` (`pwa.spec.ts`).
  - Remove the selectors that relied on `rv-` classes or on `img.rv-mark`.

- [ ] **Step 2: Run the suite and confirm it fails.** Run: `npm --prefix apps/web run build:demo && npm --prefix apps/web run test:browser`. Expected: FAIL only where the old CSS or placeholders remain.

- [ ] **Step 3: Implement the cleanup and the placeholder.** Delete the old CSS and kit. Fix every reference until `rg -n "rv-|ui/kit|app\.css" apps/web/src` returns nothing.

- [ ] **Step 4: Run the full local verification.**

  ```bash
  npm --prefix apps/web run lint && npm --prefix apps/web run typecheck && npm --prefix apps/web run test:ci
  npm --prefix apps/web run build && npm --prefix apps/web run verify:dist && npm --prefix apps/web run measure
  npm --prefix apps/web run build:demo && npm --prefix apps/web run test:browser
  ```

  Expected: every command exits 0, and `measure` reports a size within the budgets.

- [ ] **Step 5: Update the docs and the graph.**
  - `status.md`: Part A implemented; PR #96 and #98 merge notes; workspaces (Part B) next; `sw.js` chunk precaching as a follow-up.
  - Run `graphify update .`.

- [ ] **Step 6: Commit** with the message `feat(web): v3 workspace settings placeholder, browser suite and status`.
