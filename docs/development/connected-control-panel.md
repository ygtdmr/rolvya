# Connected Control panel implementation

> **2026-12-06:** The visual layer was replaced by the Owner-approved v2 direction ([ADR 0049](../decisions/0049-v2-panel-visual-direction.md)). The sections "v2 integration" and "Production artifacts and CSP" describe the current state; older paragraphs record the G1-07 to G1-09 history.

G1-07 implements `apps/web/` with React, strict TypeScript, Vite/Rolldown and read-only React Flow. It preserves ADRs 0042/0043/0048 and the [Connected Control design system](../product/connected-control-design-system.md). This is a browser foundation, not production activation or MVP release certification.

## Run and build

Use Node 24 and the committed npm lockfile:

```sh
cd apps/web
npm ci --ignore-scripts
npm run dev
```

`dev` explicitly starts the synthetic demo. `dev:connected` uses only the controller client. `build` emits the connected production application; `build:demo` emits a separate, visibly labeled `dist-demo/`. Production cannot select fixture data or the Elements gallery through URLs, local storage or API failure. Demo source is eliminated from its executable bundle. There is no production Node service.

```sh
npm run lint
npm run typecheck
npm run test:ci
npm run build
npm run verify:dist
npm run check:browser-assets
npm run build:demo
node scripts/verify-dist.mjs dist-demo
npm run licenses
npm run test:browser
npm run measure
```

Browser tests use optimized builds, not Vite HMR. `ROLVYA_CHROMIUM` can identify an installed Chromium executable. CI installs pinned Playwright Chromium/Firefox/WebKit and selects them through `ROLVYA_BROWSER_ENGINES`. Missing or blocked browser installations are not passing tests.

## Implemented product

The five sections share tokens, controls, overlays, status badges, tables and orchestration patterns. Project/task hash routes preserve selection across navigation and browser history. Projects has separate hierarchy and dependency views with one task inspector; groups never execute. Execution separates termination, pending verification, acceptance and unknown provider state. Costs distinguish holds, settlement, provisional and unknown liabilities; integer minor units use exact BigInt/Intl formatting. Approval previews cannot submit or mutate ceilings. Connections distinguish API/CLI accounts and current blockers. Results distinguish accepted evidence, candidates and isolated publication.

The demo uses synthetic A/B/G/C data. Advancing it simulates receipt of independent evidence and group acceptance without creating DAG nodes, changing budgets or contacting a backend. It never represents actual account entitlement, cloud execution, email, model output or repository publication.

Dark/light themes, English locale variants, demo-only expanded/RTL QA labels, external Inter/IBM Plex Mono/Lucide resources and system-font/labeled-control fallbacks share one implementation. Native dialogs trap and restore focus. The shared select-only combobox keeps focus and supports arrows, boundaries, typeahead, touch and nested dismissal without the native select creation path that emitted strict-CSP violations in WebKit; no policy permission is relaxed. Motion uses common CSS tokens and optional native View Transitions, with reduced-motion fallbacks. Phone layouts start with the hierarchy and use drawers. Browser reflow simulations do not establish physical-device or assistive-technology certification.

## v2 integration (2026-12-06)

The application shell (`src/app/App.tsx`) keeps the existing data core: `api/` (client, events, budget, plan), `auth/session.ts`, the exact-action hook, `platform/`, hash routes and the demo source. Only the visual layer changed.

- `src/shell/`: sign-in (password, email link or code, authenticator, recovery code), project switcher, display settings, account menu and account page.
- `src/sections/`: the five sections, reading the real `Snapshot`. `src/ui/`: shared kit (buttons, segmented controls, tabs, switches, fields, notices, empty states, load-older paging, popovers).
- `src/styles/app.css`: the only stylesheet, with light and dark tokens. Contrast was measured with axe in both themes.
- One status bar under the top bar reports offline, stale and recovery states. While the snapshot is live it stays in the document for assistive technology but takes no space.
- Real features: sign-in, renew, sign-out, plan draft, review and activation, the budget-increase exact action, paging and SSE.
- Features without an endpoint are labeled "not provided by this controller yet": password change, authenticator enrolment, the session list, members and invitations, notifications.
- Languages: English bundled; Turkish, German, Spanish and Japanese load on demand. Every catalog has the same 563 keys and placeholders (unit test).

## Rust and browser authority

`human_auth::sessions::owner::panel` reads bounded complete plan/task projections in the existing session/membership transaction. It rechecks current browser evidence, session/security state and binding before commit; reads do not extend human activity. It omits instructions, context bytes, credential references, legacy Owner strings and unsupported metadata. A runtime success without independent acceptance is displayed as unknown. Project listing is scoped and paginated (1–100). Plans over 5,000 tasks, 64 KiB per definition or 1 MB combined definitions are refused before materialization; response bytes are also bounded.

[G1-08 human browser delivery](secure-human-browser-delivery.md) now supplies the private accepted-TLS adapter, real login/session transport and authorized REST/SSE. The bare `browser_panel_routes()` compatibility router still returns `503`: mounting a router cannot install trusted facts or a success verifier. Operational deployment is not established by loopback integration. [G1-09 operational projections](operational-control-panel.md) now connect persisted attempts, finance, safe connections, accepted results/publication and redacted activity. Missing forecasts/logs remain unavailable; recorded credentials or entitlements are never represented as live production permission.

The client rejects incomplete/cyclic/overdeep plans, cross-project connection scopes, contradictory acceptance/publication metadata, broken task/attempt attribution and capability inconsistencies. SSE carries versioned invalidations only: duplicates are ignored, gaps refresh snapshots, refresh bursts coalesce to at most two per second, reads have a 10-second deadline, outages mark data stale, and explicit 401/403 clears private state and stops reconnection. No URL bearer or worker-to-human authentication conversion exists. Clear-local-view remains demo-only. Production sign-out now uses committed server session revocation; only the narrow G1-09 exact-action Owner budget-increase command is exposed; other privileged project commands remain unavailable.

## Production artifacts and CSP

The audited output has `index.html`, one minified content-hashed `app.*.js`, standalone `sw.js`, `manifest.webmanifest`, and the reviewed brand SVGs and locale catalogs listed in the [artifact contract](../architecture/web-platform-artifact-and-capability-contract.md#implemented-distribution-2026-12-06). Compiled CSS is a string in that single JS, mounted with an exact SHA-256 CSP authorization. HTML carries script SRI. No vendor/lazy chunk, stylesheet, font binary, bundled icon library, source map, `unsafe-inline` or `unsafe-eval` is permitted. The auditor examines actual recursive output, parsed HTML, JavaScript AST, CSS commitment, CSP, manifest and references; negative tests reject extra executables/assets, unusual script endings and broken integrity. HTML parsing executes no scripts and loads no resources.

React Flow vendor CSS is placed in the first cascade layer. Its positioning uses browser CSSOM; genuine browser tests check the strict policy without widening it for inline attributes. Graph SVG geometry is distinct from functional icon payloads; functional icons are external images with text fallbacks.

Vite preview applies tested CSP, no-referrer, nosniff, frame restrictions and an explicit public-static marker. The G1-08 Rust TLS adapter serves matching headers and static-only marked responses. Neither preview nor loopback TLS establishes deployed ingress security.

## PWA and recovery

Only the exact public static shell paths (the four core files plus the brand and locale files) can enter the versioned cache. All cache fetches omit credentials. APIs, queries, foreign origins, authenticated bearer requests and mutations are excluded. No private snapshots, source, billing records, challenges or offline command queue are stored. A worker preserves its coherent HTML/JS generation until a new shell is ready; explicit activation requires matching message and client origins, then cleans only older Rolvya caches. Initial installation does not reload the page. Offline/reconnection state never implies task failure or settled charges.

The favicon and manifest icon are the Owner-approved light app-icon tile SVG. Raster icons and physical installability certification remain release gates.

## Evidence and limits

Tests cover shared controls/focus, graph relationships, pagination shrink, exact currency exponents, response validation, REST/SSE revocation/replay/gaps, CSP, all five sections in both themes, six viewport widths, RTL, touch/reflow/forced colors, external-resource failure, static offline behavior and private-cache exclusion. Two independent source reviews produced reproduced regressions for graph containment, stale pagination, tab semantics, display consistency, pre-allocation byte limits, known SSE revocation and coherent shell updates. Financial over-ceiling display and vendor-layer contrast were also corrected.

`measure` profiles 200/1,000/5,000-task synthetic fixtures. The graph intentionally previews at most 200 nodes; the complete list remains searchable/paginated. Reports separate source count from rendered count, raw/gzip/Brotli size, Node V8 parse/compile, Chromium trace events, navigation/render time, heap, layout shifts and frame samples. The separate demo-only stress harness also measures 1,000 and 5,000 simultaneously rendered nodes; production still limits the preview to 200. This is not real SSE throughput or physical-device performance.

Frontend dependency auditing found a development-only minimatch advisory; the exact patched 11.0.1 override is tested with the locked ESLint/TypeScript toolchain. No advisory suppression is added. Dependabot #1 remains inaccessible/unidentified. The separate unpatched locked RSA RustSec advisory remains visible and must be distinguished from the active Linux production graph. Exact test counts, dependency database revision and final-head GitHub outcomes belong in the PR evidence.

The original G1-07 scope changed no migrations or financial/worker authority. G1-08 adds migration 0021 and browser delivery; G1-09 adds index-only 0022 and operational read/budget integration; final icons, deployed ingress, installation/provider/remote isolation and physical-device/screen-reader gates remain incomplete. No real credentials, paid operations or user-repository publication are used.

Rendered optimized-demo evidence: [desktop](images/connected-control-desktop.png) and [phone](images/connected-control-mobile.png). These show genuine Chromium rendering with external-resource fallbacks, not a design mockup or physical-device capture.
