---
title: Brand Evolution and Asset Provenance
status: Proposed
category: product
last-reviewed: 2026-12-06
tags: [brand, logo, identity, license, trademark, historical]
---

# Brand evolution and asset provenance

## Why this record exists

The Rolvya naming and visual identity conversation contained several **successive preferences**. Preserving the full evolution is useful for later AI coding agents, but **earlier variants must not overwrite the last explicit owner-approved direction**. The current design status is described in [brand positioning](brand-positioning.md); the [decision register](../decisions/README.md) governs accepted product policy.

This reconstruction is based on **retrievable historical conversation excerpts and summaries**, not a line-by-line complete transcript. A formal trademark clearance report is not available. The accepted logo sheet is `assets/logo_variations.png`. Since 2026-12-06 the repository also holds SVG versions of it, hand-converted at the Owner's explicit request; see [SVG logo assets](#svg-logo-assets-2026-12-06).

## Naming timeline and current rule

1. The user wanted a short, natural-sounding single-word technology identity and prioritized conflict checks on **GitHub and X**. Earlier proposals including **Dagyro** and **Velnqo** were rejected.
2. **Rolvya** was selected. It is a coined name with no established dictionary meaning, acronym expansion or direct linguistic claim about DAGs/agents.
3. Prior quick search observations are not a trademark or username/domain guarantee. Github/X account availability and commercial trademark conflicts **must not** be declared cleared from historical snapshots.
4. **Approved:** name **Rolvya** with normal capitalization; spelling **Rolvya** in official repository and user-facing copy. Do not rename or invent an expansion.

## Visual design evolution (historical, not all current)

| Stage | Evidence and intent | Status today |
| --- | --- | --- |
| Early brand brief | Old-money, classy, elegant, timeless, professionally proportioned; golden-ratio-aware concept, sometimes shield/serif forms | **Explored creative direction**, not a guarantee of mathematical golden ratio |
| Intermediate palette | **Midnight Brass**: Midnight Navy `#0F172A`, Porcelain `#F8F6F1`, Brass `#B08D57`, Slate `#6B7280`, Deep Blue `#1E3A5F`; flat palette/logo board and variants requested | **Historical intermediate palette**, explicitly **not** authority to reintroduce brass/gold |
| Later correction | Asked to simplify, remove letters/characters in symbol, avoid gold, better reflect orchestration and distributed agents | **Supersedes gold/accent and ornate variants** |
| Final user approval | User accepted the existing selected **wordless geometric mark** and **navy/light blue/gray-dominant** treatment, said name/logo/design/colors are finished and should not be modified | **Approved; preserve accepted design** |
| Future deliverables | Master SVG, exact current final HEX values, favicon/16px legibility, monochrome and alternate lockups | SVG versions of the mark, wordmark, lockups and app icon now exist (see below). PNG/ICO exports and a monochrome version remain open |

Some historical prompts asked for wordmark and avatar variants; these are **prompt requests**, not proof that every resulting variant was approved or exists in the source repository. The accepted symbol was described as geometric and suggestive of several agents/coordinated motion; do not derive exact geometry or SVG paths from those prose descriptions.

**Binding creative boundary:** navy/blue/gray; **no gold**; do not modify finalized logo absent explicit owner request. Use the SVGs in `assets/brand/` for every logo placement; never draw a new lookalike. If the exact final palette is needed for CSS, use the colours measured from the logo sheet (below), not the superseded Midnight Brass swatches.

## SVG logo assets (2026-12-06)

On 2026-12-06 the Owner asked an agent to convert the logo sheet into high-quality SVG by hand, without an automatic tracing or vectorizing tool. This explicit request replaces the earlier rule that no agent draws or traces the logo. It covers only faithful conversion of the accepted sheet, not redesign.

**Method.** The agent measured each part of the largest mark (303 × 292 px) and of the largest serif wordmark (390 × 133 px) on the sheet at sub-pixel precision. It then wrote each outline by hand as straight lines, true circular-arc corners and cubic curves:
- Straight edges of the mark are exactly 45°.
- Matching corners share one radius: 14.5 for the small nodes, 16.2 for the top node, 16.75 for the pill corners.
- Wordmark stems are exactly vertical, and the serif bottoms share one baseline.

Each SVG was rendered and compared pixel by pixel with the sheet. The mark outline is within about 0.3 px of the source edge, and the mean luminance difference is 2.3 of 255.

Known faithful details:
- The top node is larger than the other three.
- The left node is a darker navy.
- The neck that joins the right node to the body blends from navy to deep blue.
- The top serifs of `v` and `y` touch, as they do on the sheet.

| File | Content |
| --- | --- |
| `assets/brand/rolvya-mark.svg` | Mark, original colours (light backgrounds) |
| `assets/brand/rolvya-mark-reversed.svg` | Mark, reversed colours (dark backgrounds) |
| `assets/brand/rolvya-wordmark.svg`, `rolvya-wordmark-reversed.svg` | Serif "Rolvya" wordmark as outlines; no font file or font licence needed |
| `assets/brand/rolvya-lockup.svg`, `rolvya-lockup-reversed.svg` | Horizontal primary lockup; proportions measured from the sheet's "Primary" variant |
| `assets/brand/rolvya-app-icon.svg` | Light app-icon tile (porcelain `#F6F3EF`, corner radius 88/512) with the mark at 64.4 % width |

**Colours measured from the sheet** (the sheet's printed swatch labels differ slightly from its rendered artwork; the artwork wins):

| Part | Colour |
| --- | --- |
| Body (navy) | `#0A1E37` |
| Top, right and bottom nodes (deep blue) | `#13365E` |
| Left node | `#0B2442` |
| Upper pill / lower pill | `#8EA9C3` / `#7996B5` |
| Wordmark | `#08172C` |
| Reversed light parts | `#F9F9F9` |

**Owner placement decisions (2026-12-06):**
- App top bar, desktop and phone: the mark SVG followed by "Rolvya" as plain Inter text.
- Dark theme: the reversed mark.
- Favicon and installed-app icon: the light app-icon tile.
- Sign-in screen: the horizontal primary lockup.
- The serif wordmark is used on the loading screen, in the README and GitHub social preview, and in email headers. It is not used in empty states.
- The logo never animates.

PNG and ICO exports of the app icon (`favicon.ico`, 180, 192 and 512 px, maskable 512 px) are rendered from `rolvya-app-icon.svg` in the frontend integration change. That change also updates the `verify-dist` icon guard, as described in [device and screen-reader certification](../development/device-and-screen-reader-certification.md).

## Messaging and slogan

- Approved short description: **“Open-source orchestration for AI coding agents, with dependency-aware task planning and parallel execution.”**
- Approved tagline: **“One Plan. Many Agents.”**
- User requested the slogan not be repeated unnecessarily; in the repository README it should appear **once**, not in multiple decorative headings/footers.
- Communication must distinguish **planned capability**, **approved design**, **implemented code**, and **tested/verified release**. Brand positioning cannot promise a shipped system before it exists.

The full tagline is quoted here once for historical precision. That is not permission to duplicate it throughout product marketing.

## Current source license and brand rights

**Current approved source-code license: MIT** (SPDX: `MIT`), as published in [LICENSE](../../LICENSE). It permits commercial use, copying, modification, distribution and sublicensing subject to retaining the required notices. Source licensing does not automatically grant rights to project names, trademarks or separately protected logo assets.

No legal opinion or trademark registration is implied. Future organization transfer, dual licensing, contributor agreements, source attribution and brand/logo usage rules require separate legal review and explicit owner decisions.

The user also discussed proposed GitHub repository discovery topics such as `ai-agents`, `multi-agent`, `orchestration`, `coding-agents`, `developer-tools`, `open-source` and `DAG`. These are **historical suggested metadata**, not proof that all topics were actually configured on the repository. The repository About/topics require separate authorized settings changes and review.

## Initial repository and possible future organization

- Approved publishing arrangement: public personal GitHub account, repository `ygtdmr/rolvya`, branch `main`; current source license MIT.
- Possible later company/organization identity was discussed, **not** an authorization to move the repository, rename it, transfer credentials or register a trademark without explicit owner direction.
- GitHub is the source of truth for code and English portable Markdown; Obsidian is optional for viewing/editing Markdown.

## Provenance to preserve before a public product launch

| Evidence | Current status | Required next action |
| --- | --- | --- |
| Final logo raster supplied/accepted in past chat | `assets/logo_variations.png` (1536 × 1024 logo sheet) | Keep unchanged as the conversion source |
| Master scalable SVG | Hand-converted SVGs in `assets/brand/` at the Owner's request (2026-12-06) | Use these for every placement; changes need explicit Owner approval |
| Final brand HEX palette | Measured from the sheet's artwork (see table above) | Owner may adjust; record any change here |
| X handle / GitHub naming check | Historical preference for checking, not ongoing guarantee | Recheck live availability as a separate task when relevant |
| Trademark search/registration | No record of completed clearance | Legal research before registration/commercial branding if desired |
| Logo use and brand license | Not specified | Separate legal/asset policy from MIT-licensed source code |
| Domain/website | No approved address confirmed here | Remain open |
| Org/company migration | Idea only | Do not initiate without explicit owner authorization |

## Anti-regression checks for AI agents

- A branding PR introducing gold/brass from an old prompt without new owner approval is rejected.
- A license document restricting commercial reuse, or omitting the MIT copyright and permission notice, is inconsistent with the approved project license.
- A speculative “Rolvya means …” etymology or guaranteed unique name conflicts with source evidence.
- A README update inserting the tagline in multiple sections is inconsistent with the writing preference.
- A new logo SVG drawn from text description cannot be labeled the final approved logo. Only the Owner-requested conversions in `assets/brand/` are canonical.
- A move to an organization, another license or protected brand governance requires explicit owner authorization.

Related: [current brand positioning](brand-positioning.md), [historical conversation audit](../project/historical-decision-audit.md), [decision register](../decisions/README.md), [product vision](vision.md), [documentation policy](../development/documentation-policy.md).
