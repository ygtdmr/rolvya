---
status: Protocol and report template; no physical-device or manual screen-reader run has been recorded
issue: https://github.com/ygtdmr/rolvya/issues/60
---

# Physical-device and screen-reader certification (PROD-07)

PROD-07 ([#60](https://github.com/ygtdmr/rolvya/issues/60)) closes the release blocker *Browser/accessibility* in [release-candidate validation](release-candidate-validation.md#offline-candidate-gate). The automated frontend suite already covers Chromium, Firefox and WebKit, axe audits, keyboard flows and the four-file production artifact. It does not cover three things, and this page defines how a person certifies them:

1. **Final icons**, from the Owner's approved master asset.
2. **PWA install and offline behavior** on real iOS, Android and desktop devices.
3. **A manual screen-reader pass** with VoiceOver, TalkBack and NVDA over the five panel sections.

Nothing on this page is a recorded result. A run counts only when its report (below) is filled in by the person who did it and is linked from [status.md](../project/status.md).

## Order of work

```mermaid
flowchart LR
  A[Owner supplies master asset] --> B[Icons exported and wired]
  B --> C[dist verifier accepts icons]
  C --> D[Device install and offline runs]
  C --> E[Screen-reader runs]
  D --> F[Report linked from status.md]
  E --> F
```

Device install runs depend on the icons: Chromium does not offer installation without a 192 px and a 512 px PNG icon, and today the manifest ships `"icons": []` on purpose. The screen-reader runs do not depend on the icons and can start first.

## 1. Final icons

Binding rules: [brand provenance](../product/brand-history-license-governance.md) and the [browser artifact contract](../architecture/web-platform-artifact-and-capability-contract.md).

- The master is `assets/brand/rolvya-app-icon.svg`: the Owner-selected light app-icon tile, hand-converted to SVG from `assets/logo_variations.png` at the Owner's request on 2026-12-06 (see [SVG logo assets](../product/brand-history-license-governance.md#svg-logo-assets-2026-12-06)). PNG and ICO exports are rendered from it. No agent redesigns or recolors the logo.
- Required exports, all external files and never inlined: `favicon.ico`, `apple-touch-icon.png` (180 × 180), `icons/pwa-192.png`, `icons/pwa-512.png`, and a maskable 512 px icon if the safe zone holds the mark.
- `apps/web/scripts/verify-dist.mjs` currently fails any build that declares icons ("brand icon provenance is unverified"). That guard changes only in the PR that adds the Owner's exports. That PR also verifies PNG dimensions, MIME types and references, and keeps the application output at exactly one app JS, one `sw.js`, `index.html` and the manifest. Icon files are allowed in addition to these four.

## 2. Devices: install and offline

Use a production build served over HTTPS with a certificate the device trusts. A plain `http://` origin is not a valid run. Record exact OS and browser versions.

| Platform | Minimum run |
| --- | --- |
| iOS Safari (current and previous major iOS) | Add to Home Screen; launch standalone; icon and name correct |
| Android Chrome (current) | Install prompt or menu install; launch standalone; maskable icon not clipped |
| Desktop Chrome or Edge (Windows or macOS) | Install from the address bar; launch in its own window |
| Desktop Safari on macOS (current) | Add to Dock where offered; otherwise record "not offered" |
| Desktop Firefox (current) | No install expected; record that the site works as an ordinary page |

For each installed platform:

1. **Online launch.** Sign in. Open all five sections. The connectivity banner reads "Snapshot current".
2. **Offline launch.** Turn on airplane mode, then relaunch. The static shell loads. The banner states that project state cannot be confirmed. No project data, session, cost figure or approval control appears from cache. The [service worker](../../apps/web/public/sw.js) caches the public shell only.
3. **Reconnect.** Turn networking back on. The panel revalidates without reinstalling. Approval commands stay paused until the snapshot is current again.
4. **Update.** Deploy a new build. The installed app picks up the new `app.*.js` after a relaunch, and no mixed old and new shell appears.
5. **Uninstall.** Uninstalling removes the icon. Signing in again works.

## 3. Screen readers

Use the production build at 100 % and 200 % zoom. Use each reader's default verbosity. The automated axe audit does not replace this pass ([UX and accessibility contract](../product/web-ux-and-accessibility-contract.md), item 8).

| Reader | Platform |
| --- | --- |
| VoiceOver | iOS Safari and macOS Safari |
| TalkBack | Android Chrome |
| NVDA (current) | Windows with Firefox or Chrome |

Check each of the [five sections](../product/connected-control-design-system.md#five-sections--one-continuous-workflow):

| Section | What the reader must convey |
| --- | --- |
| Sign-in (before the sections) | Field labels; error text; the step-up code request; the result of the email or password step |
| Projects | Landmark and heading order; project selector name and value; the accessible task tree as the alternative to the read-only graph; selecting a task opens the inspector, which is announced |
| Execution | Attempt timeline entries in order; status words, not colors alone; blockers |
| Costs & Approvals | The four cost classes and the three estimates as text; the exact ceiling change in the approval preview; the "Approval commands are paused" status during revalidation; the commit result, or the uncertain-response alert |
| Connections | Credential mode for each connection; a blocked entitlement as text; no secret is read aloud |
| Results & Activity | Result, Git ref and audit entries; filter changes are announced |

Across all sections:

- Every action can be reached and operated without a pointer.
- Focus never lands behind an open dialog. Closing a dialog returns focus to its trigger.
- Toasts and live status messages are read once, without interrupting the user's current input.
- With reduced motion on, no information depends on motion.

## Report template

Copy this block into a comment on [#60](https://github.com/ygtdmr/rolvya/issues/60), one per device or reader. Do not include screenshots that show credentials, codes or private project data.

```markdown
### PROD-07 run
- Tester: (role only)
- Date (UTC):
- Build: commit SHA and app.*.js file name
- Origin: HTTPS host (no private addresses or credentials)
- Device / OS version:
- Browser and version:
- Screen reader and version (if any):

| Step or section | Result (pass / fail / not offered) | Notes |
| --- | --- | --- |
| ... | ... | ... |

Deviations and defects (each linked to an issue):
```

PROD-07 is complete when every row of both tables has a pass, or an accepted and documented deviation, on the listed platforms, and when [status.md](../project/status.md) links the reports.
