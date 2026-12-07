# ADR 0049 — Owner-approved v2 panel visual direction and brand file delivery

Status: **Approved 2026-12-06; implemented in `apps/web/`; physical-device and screen-reader certification pending. The visual direction (decision 1) and the single-JS constraint it kept are superseded by [ADR 0051](0051-v3-panel-stack-and-code-split-distribution.md) (2026-12-07); logo, brand-file, language and honesty rules stay.**
Date: 2026-12-06
Owner instruction: Redesign the whole web panel visual layer from two reference screen recordings, review a prototype of every section, then integrate it into the real application with nothing missing on the frontend. The Owner approved each prototype section and then said "entegrasyona başla, frontend tarafında hiçbir eksik olmasın" (start the integration; nothing may be missing on the frontend).

## Context

[ADR 0048](0048-owner-delegated-cohesive-ui-design.md) delegated visual design to the agent and adopted the "Connected Control" look. In 2026-12 the Owner chose a different, explicit direction from two references: a graph workspace (narrative panel linked to a node graph, Graph/Table toggle, layout menu, floating inspector, staggered build animation) and an agent state machine (live current-state glow, time and entry metrics, transition popovers, light and dark themes). The Owner also supplied hand-converted SVG versions of the approved logo and decided where each logo variant appears.

## Decision

1. The panel uses the **v2 visual direction**:
   - Projects shows the plan narrative beside the read-only React Flow DAG, with an accessible task hierarchy tab.
   - Execution shows a fixed attempt state machine.
   - Costs & Approvals shows the amber "waits for a person" request with one budget axis.
   - Connections shows a trust map around the controller.
   - Results & Activity shows a five-step provenance chain and a ledger-ordered feed.
   - A top bar holds the project switcher, the five section links, display settings and the account menu.
2. This replaces ADR 0048's **Connected Control palette, layout and component look**. ADR 0048's delegation, its Elements-first rule, motion and reduced-motion rules, progressive CSS, Inter / IBM Plex Mono typography and external Lucide icons remain in force. Ordinary refinements still need no new Owner approval loop. Logo placement still does: every new logo placement is asked first.
3. **Logo placement (Owner decision):**
   - The top bar shows the same horizontal lockup as sign-in; the dark theme uses the reversed lockup. (Amended by the Owner on 2026-12-07: "login ekranındaki logoyu baz alalım". Before, the top bar showed the mark followed by "Rolvya" in Inter.)
   - Sign-in uses the horizontal lockup.
   - The favicon and the PWA manifest use the light app-icon tile.
   - The serif wordmark is reserved for the loading screen, README and social images, and email headers.
   - The logo is never animated.
4. **Brand files ship as separate external files.** Each one is byte-identical to its reviewed source in `assets/brand/`. They are never inlined, embedded in JS or CSS, or turned into components. The distribution verifier checks provenance and inert content.
5. **Languages:** English is bundled. Turkish, German, Spanish and Japanese ship as separate content-hashed JSON catalogs, loaded on demand. Demo builds keep the QA pseudo-locales.
6. **Honesty rule:** a feature without a controller endpoint is shown as "not provided by this controller yet". Examples are password change, authenticator enrolment, the session list, members and invitations, and a notification inbox. It is never drawn as working.

## Unchanged constraints

- [ADR 0042](0042-five-section-web-panel-navigation.md): exactly five sections.
- [ADR 0043](0043-single-bundle-browser-platform-and-ux-boundary.md): one minified application JS with the CSS inside, a separate `sw.js`, strict CSP and no extra script or stylesheet. Allowed external files now include the reviewed brand SVGs and the locale catalogs listed in the [artifact contract](../architecture/web-platform-artifact-and-capability-contract.md#implemented-distribution-2026-12-06).
- WCAG 2.2 AA, React Flow for the read-only DAG with a separate accessible hierarchy, and the Rust-only, SQLite-authoritative backend.
- Organizations are not introduced. The project switcher lists only authorized projects. An organization entity would need its own ADR.

## Consequences

- The Rust browser asset loader and the operational asset digest accept the flat brand and locale file names, within explicit size limits, and still reject everything else.
- The [Connected Control design system](../product/connected-control-design-system.md) remains the reference for Element, motion and accessibility rules. For palette, layout and section composition, this ADR and the implemented `apps/web/src/styles/app.css` tokens are authoritative.
- Physical-device and screen-reader certification ([PROD-07](../development/device-and-screen-reader-certification.md)) is still required before any release claim.

Related: [brand governance](../product/brand-history-license-governance.md), [panel implementation](../development/connected-control-panel.md), [status](../project/status.md).
