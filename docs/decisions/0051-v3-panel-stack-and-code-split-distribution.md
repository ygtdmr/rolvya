# ADR 0051 — v3 panel: library stack, code-split distribution and reference visual direction

Status: **Approved 2026-12-07; implementation in progress on `codex/v3-panel`**
Date: 2026-12-07
Owner instruction: "frontend tasarımını değiştirelim … front-end deki en iyi en hızlı kütüphaneleri kullanalım ki front-end altyapısı çok iyi olsun (tailwind.css) gibi" and "uygulamanın tek bir js olmasına gerek yok, yeterki en iyi kütüphaneler kullanılsın, sonrasında sw.js desteği eklersin". The Owner approved the design in [the v3 design document](../superpowers/specs/2026-12-07-v3-panel-and-workspaces-design.md), including the sidebar logo placement.

## Context

[ADR 0043](0043-single-bundle-browser-platform-and-ux-boundary.md) required exactly one application JavaScript file with the CSS inside it and no bundled font or icon payloads. [ADR 0049](0049-v2-panel-visual-direction.md) set the v2 visual direction, which is a dark graph workspace with a top bar. The Owner now wants:

- a new look, taken from four reference images of a light analytics dashboard;
- the strongest current frontend libraries;
- and explicitly no longer the single-file rule.

## Decision

1. **The single application JS rule of ADR 0043 is superseded.** The production distribution is code-split:

   | File | Rule |
   | --- | --- |
   | `index.html` | Has the CSP meta element. The entry script and the stylesheet both carry SHA-384 SRI. |
   | `app.<hash>.js` | Exactly one entry script. |
   | `chunk-<hash>.js` | Lazy route and library chunks, reachable from the entry. |
   | `app.<hash>.css` | Exactly one stylesheet, compiled by Tailwind CSS. |
   | `font-<hash>.woff2` | Self-hosted Inter Variable and IBM Plex Mono. |
   | `sw.js`, `manifest.webmanifest` | Same roles as before. |
   | `rolvya-<name>.<hash>.svg`, `locale-<xx>.<sha12>.json` | Same as ADR 0049. |

   - The directory stays flat and holds 5 to 128 files.
   - Size limits: 1 MiB per script, 512 KiB for the stylesheet, 256 KiB per font.
   - The Rust browser asset loader, the operational asset digest and the release manifest accept exactly these names.
2. **CSP stays strict and gets tighter:**

   ```text
   default-src 'none'; script-src 'self'; style-src 'self'; style-src-attr 'none'; img-src 'self'; font-src 'self'; connect-src 'self'; worker-src 'self'; manifest-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'
   ```

   The header also carries `frame-ancestors 'none'`. Fonts and icons are no longer fetched from `cdn.jsdelivr.net`, so no third-party origin remains.
3. **Fonts and icons may now be bundled.** The rule against bundling them is superseded. Icons come from `lucide-react`; only the icons the panel uses are bundled. Fonts are self-hosted `woff2` files.
4. **Library stack:** Tailwind CSS v4, shadcn/ui component source on Radix primitives (copied by hand into the repository), `class-variance-authority`, `tailwind-merge`, `clsx`, TanStack Router, Query, Table and Virtual, visx for charts, `motion`, `cmdk`, `react-hook-form` with `zod`, and the React Compiler. React Flow stays.
5. **Routing:** the panel uses browser-history URLs, such as `/p/<project>/execution?task=<id>`. The controller serves `index.html` for route paths, which match `^/[A-Za-z0-9_/-]+$` with no empty segment, at most 256 bytes long and outside `/api/`. Every file and API path keeps its exact handling. Old `#/…` links are redirected in the browser.
6. **Visual direction:** a light dashboard after the Owner's reference images, with a matching dark theme. Its elements are:
   - a left sidebar;
   - large page titles;
   - near-white cards;
   - hatched chart marks;
   - one tone scale: critical, risk, below target, primary, on target, neutral;
   - a "Needs you" list;
   - at most one highlight card per page, shown only for a real pending item.

   This replaces ADR 0049's palette, layout and composition. The reference product's name, logo and data are never copied.
7. **Logo placement (Owner decision, 2026-12-07):**
   - The sidebar shows the horizontal lockup, reversed in the dark theme.
   - The collapsed sidebar shows the light app-icon tile.
   - All other placements from ADR 0049 stay unchanged.
8. **Service worker:** `sw.js` caches the shell: the entry, the stylesheet, the fonts, the brand files and the catalogs. It also answers offline navigations with the cached `index.html`. Precaching the lazy chunks is a follow-up, decided by the Owner in this same instruction.

## Unchanged

- From [ADR 0042](0042-five-section-web-panel-navigation.md): exactly five sections.
- From ADR 0043:
  - React with TypeScript and Vite;
  - the read-only React Flow DAG with a separate accessible hierarchy;
  - REST and SSE;
  - a separate `sw.js`;
  - WCAG 2.2 AA.
- From [ADR 0048](0048-owner-delegated-cohesive-ui-design.md): the Elements-first rule and the motion and reduced-motion rules.
- From ADR 0049: the honesty rule (a feature without a controller endpoint is shown as "not provided by this controller yet"), brand file provenance and the locale catalogs.

## Consequences

- `scripts/verify-dist.mjs` now checks the code-split distribution:
  - every chunk is reachable from the entry;
  - there is no runtime code evaluation;
  - there are no external URLs, source maps, inline scripts or inline styles;
  - the CSP string is exact;
  - the entry and the stylesheet carry SRI.
- Lazy chunks are not SRI-pinned in HTML. They are same-origin, content-hashed and covered by the operational asset digest and the release manifest.
- The design system document remains the reference for Element, motion and accessibility rules. For palette, layout and composition, this ADR and `apps/web/src/styles/tokens.css` are authoritative.

Related: [design](../superpowers/specs/2026-12-07-v3-panel-and-workspaces-design.md), [plan](../superpowers/plans/2026-12-07-v3-panel-part-a.md), [artifact contract](../architecture/web-platform-artifact-and-capability-contract.md).
