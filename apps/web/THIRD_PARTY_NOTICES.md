# Frontend third-party notices

Rolvya remains MIT licensed. The production entry script carries the complete notices for runtime dependencies, generated from the committed npm lockfile. `npm run licenses` verifies the runtime license inventory. Build and test tooling is development-only.

- React and React DOM — MIT, Meta Platforms, Inc. and affiliates.
- React Flow (`@xyflow/react` and `@xyflow/system`) — MIT, webkid GmbH. The application keeps the React Flow attribution.
- Radix primitives (`radix-ui`) — MIT, WorkOS. Component source adapted from shadcn/ui — MIT, shadcn.
- TanStack Router, Query, Table and Virtual — MIT, Tanner Linsley.
- visx — MIT, Airbnb; it vendors D3 modules (ISC, BSD-3-Clause for `d3-ease`).
- motion — MIT, Motion Division. cmdk — MIT, Paco Coursey. zod — MIT, Colin McDonnell.
- class-variance-authority — Apache-2.0, Joe Bell. tailwind-merge — MIT, Dany Castillo. clsx — MIT, Luke Edwards.
- Lucide icons (`lucide-react`) — ISC; inherited Feather icons keep their MIT notice. Only the icons the panel uses are bundled.
- Inter (`@fontsource-variable/inter`) — SIL Open Font License 1.1, Rasmus Andersson and contributors. [Source and license](https://github.com/rsms/inter/blob/master/LICENSE.txt).
- IBM Plex Mono (`@fontsource/ibm-plex-mono`) — SIL Open Font License 1.1, IBM Corp. [Source and license](https://github.com/IBM/plex/blob/master/LICENSE.txt).
- `react-remove-scroll-bar` — MIT, Anton Korzunov; `react-compiler-runtime` (used by React Flow) — MIT, Meta Platforms, Inc. and affiliates. These packages ship no license file; the reviewed notices are in `scripts/vendor/notices/`.
- Other transitive runtime notices, including Zustand, classcat, scheduler, tslib (0BSD), isbot and robust-predicates (Unlicense), are reproduced in the generated license banner.

Fonts are served as self-hosted `woff2` files from the same origin (ADR 0051). No third-party origin is contacted. The logo files stay separate, byte-identical copies of `assets/brand/`.
