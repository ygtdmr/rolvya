---
status: Implemented build tooling, installed offline journey and CI offline candidate assessment; offline release candidate v0.1.0-rc.1 tagged on the Owner's instruction (human review waived)
---

# Release candidate validation

G1-12 adds a build-host Rust tool, `apps/release`, around the existing controller packager. It is not deployed as a controller or credential authority. No migration or runtime authorization changes are included.

Final verification also reproduced a SQLx 0.8.6 pool-close race: a connection returning after the initial idle scan could survive an awaited close. `PlanStore::close` now drains those finite late returners after closing acquisition. A deterministic real-SQLite barrier test fails with the former implementation and verifies zero remaining pooled connections, committed bytes and integrity with the correction. This is graceful pool shutdown, not a guarantee that SQLite WAL files are empty or removable. Metadata tests use a separate unopened inode for deliberately invalid sidecars and preserve real database close/reopen checks.

Email browser tests retrieve only an exact, new, independently delivered synthetic login message through private test-process IPC. They retain actual Rust/TLS/UI authentication and assert the first confirmation/session/projects/snapshot requests independently, with redacted status diagnostics. The fixture does not introduce a production mail authority, bypass explicit Magic Link confirmation or weaken cookies, CSP or Service Worker tests.

## Commands and provenance

From clean reviewed source, with Rust 1.99.1, Node 24 and npm 11.21.3:

```bash
bash scripts/package-controller.sh /absolute/new/candidate
target/release/rolvya-release verify /absolute/new/candidate EXPECTED_MANIFEST_SHA256
target/release/rolvya-release archive "$PWD" /absolute/new/candidate EXPECTED_MANIFEST_SHA256 /absolute/new/candidate.tar.gz
target/release/rolvya-release verify-archive /absolute/new/candidate EXPECTED_MANIFEST_SHA256 /absolute/new/candidate.tar.gz
target/release/rolvya-release installed-prefix /absolute/new/candidate EXPECTED_MANIFEST_SHA256
target/release/rolvya-release require-offline /absolute/new/candidate EXPECTED_MANIFEST_SHA256
# Separate target directory, so that the journey's features cannot reach the distribution:
cargo build --release --locked -p rolvya-release --features journey --target-dir /absolute/acceptance-target
/absolute/acceptance-target/release/rolvya-release installed-journey "$PWD" /absolute/new/candidate EXPECTED_MANIFEST_SHA256
```

`require-offline` always fails: offline qualification also needs the Owner's human security review, which no tool supplies (see [offline candidate gate](#offline-candidate-gate)). The prefix fixture requires a dedicated non-root build-host identity and genuinely protected filesystem metadata. It never accepts a test success flag or changes host ownership guards.

`SOURCE.json` records source/lock/toolchain/target/build inputs. `MANIFEST.json` commits every payload file, size and mode. `MANIFEST.sha256` is detached integrity metadata and is explicitly outside the manifest's payload to avoid circular hashing. Obtain the expected manifest digest through a trusted channel; hashes alone do not authenticate a publisher or protect a fully compromised build host. The archive is deterministic USTAR/gzip with commit time, sorted names, fixed ownership and verified payload bytes. Verification never extracts untrusted archive paths.

The package contains only the optimized controller, four production web files, configuration example, systemd unit, MIT license, third-party notices, SPDX 2.3 SBOM, provenance, coverage and evidence reports. It contains no Node runtime, build tool, credentials, databases, backups or recovery kit. Distribution inspection rejects extra files, traversal, links, special files and unexpected executable modes. Builds reject unreviewed compiler/native SQLite overrides. A fresh target directory is supported for independent rebuilds.

## Supply chain

The SBOM traverses the locked Linux controller normal/build closure, separately describing build-only dependencies. A normal closure can include compile-time procedural macros; membership does not claim every crate is linked into the executable. Rendered browser modules retain their exact npm installation directories and versions; type-only and test tooling are not labeled deployed code. Cached registry archive SHA-256 values are checked against the exact Cargo-generated v4 lock checksum before inclusion; extracted-source reuse cannot waive that check. Unsupported lock formatting fails closed. Deployed-file SHA-256 values and SPDX relationships are included. The pinned upstream SPDX schema is validated with the already locked AJV build dependency. Unknown license expressions and missing notices fail packaging. Nested vendored notices are retained.

RC-01 ([#45](https://github.com/ygtdmr/rolvya/issues/45)) identifies Dependabot alert #1 as GHSA-8ffr-xgwf-xj56 in `aws-smithy-json` and locks the patched 0.62.7. The full-lock `rsa 0.9.10` (RUSTSEC-2023-0071) entry is a reviewed lock-only exception, absent from every normal/build/dev graph on every target. The newly published bundled-SQLite advisory RUSTSEC-2026-0459 has no reachable patched SQLx release and is a **Proposed** scoped exception pending Owner security review. Evidence, scope and removal conditions: [dependency advisory hygiene](dependency-advisories.md). External font/icon resources are not bundled; their separate provenance remains in [frontend notices](../../apps/web/THIRD_PARTY_NOTICES.md).

## Installed acceptance and release decisions

The installed-prefix fixture executes the manifest-verified optimized controller directly. It creates a disposable private layout, guarded key setup, a separately signed **synthetic** enrollment proof, real password-verifier enrollment, existing-key restarts, encrypted SQLite backup, independent encrypted key kit, isolated database/key restoration and readiness checks. Wrong-key/replay attempts fail; restored financial/provider holds remain closed. Reports contain only stage outcomes, durations and sampled subprocess RSS. Temporary identities, passwords, signing material, database and recovery bytes are deleted with the fixture and never uploaded as evidence. Zeroization/substrings cannot prove hardware or whole-host secrecy.

This prefix does **not** prove real password login over installed HTTPS, authenticated project binding, complete worker scheduling, independent verification or Git publication through the installed service. Existing genuine SQLite/TLS/HTTP component suites remain valuable separate evidence. `COVERAGE.json` enumerates every PR-001–037 and AC-001–184, retaining missing implementation separately from unavailable external authorization. Test-source links locate fixtures; they are not execution receipts.

RC-05 adds the installed offline journey. `installed-journey` checks that the source is clean and at the candidate's commit, builds the optimized `rolvya-controller-offline` itself, and runs the whole journey twice: on the build host, and in a Debian container without network, read-only, non-root, without capabilities and limited to 2 GiB. The container checks these restrictions from inside, and reports its measured cgroup peak. The journey serves the packaged browser assets and covers setup, password login, binding, email sign-in through a loopback receiver and a signed delivery statement (RC-09), consents, planning, activation, parallel work, the dependent task, one classified transient failure with and without consent to its retry, independent verification, exact-byte publication, reconciliation, the signed activity archive with Owner retrieval and detected tampering (RC-06), an orderly stop, history migration (RC-07), key rotation with an older backup restored (RC-08), and a separated recovery drill whose recovery point and time the report records (RC-09). The report holds only stage names, durations, memory, digests and the decision. No report can be imported: only the process that ran the journey marks it as passed, with the separate evidence kind `installed_offline_binary`, which never satisfies a check that requires `installed_binary`.

The offline binary is **not** the distributed binary. Model, AWS, GitHub, charges and the identity issuer are simulated. `COVERAGE.json` lists, per requirement, the journey stages that exercise part of it (`installedJourneyStages`, 35 of 221 rows); exercising a row completes no criterion and changes no classification. The sealed `EVIDENCE.json` keeps the journey `unverified`, because the distribution must be reproducible; the outcome is in the separate `installed-journey.json`, whose decision shows the journey passed and names the remaining tracked work (RC-09, or external authorization) for every open check. No domain is closed by the journey alone. The offline protocol parts of email delivery and off-host recovery are exercised by the stages `email-sign-in-after-signed-offline-delivery` and `separated-recovery-drill-measured` ([offline mail and recovery drill](offline-validation-profile.md#rc-09-offline-mail-and-separated-recovery-drill)); the gate does not yet count them.

The release work is split over three jobs. After the repository and secret gates, **Release build and installed acceptance** builds and inspects the actual archive, executes the prefix and runs the installed journey, while **Independent release rebuild** builds the distribution again on another runner. **Release candidate assessment** runs only after those two and the Rust and frontend gates succeed, and compares every distributed byte. The two builds pass their results on as one-day input artifacts, which are not candidates. The assessment job uploads only a build candidate and redacted reports to CI artifacts. A green **assessment job** means assessment completed; it is not offline release qualification. No tag, GitHub Release, production deployment or merge is created. The **Container image** job packs the same distribution into an image and installs it ([container image](../operations/container-image.md)); on `main`, **Publish container image** pushes it to GitHub Packages after the required checks.

`buildCandidateQualified` can describe a successfully sealed build. `offlineEvidenceComplete` and `offlineReleaseCandidateQualified` are described in the [offline candidate gate](#offline-candidate-gate). Live AWS/charging/email/PKI/off-host evidence has separate production requirements and explicit offline-protocol counterpart checks. Missing real provider proof alone cannot make a fully demonstrated offline simulator journey fail. `productionReleaseQualified` and `paidExecutionAuthorized` remain false; no imported report or configuration override can grant execution authority.

### Local demo (preview only)

`scripts/local-demo.sh` runs the same offline journey on the developer's machine and then keeps the service open for manual use at `https://localhost:9443` (`ROLVYA_DEMO_PORT` changes the port). It builds the web panel and both binaries in Docker as uid 1000, in the volumes `rolvya-demo-work` and `rolvya-demo-cargo`, and runs `rolvya-release offline-demo OFFLINE_BINARY WEB_DIR PORT` (feature `journey`).

The demo installs from an empty disk and prints the sign-in details. It sets up two projects:
- `project-o` runs the whole journey: consents, an activated plan, parallel work, one consented retry, verification and simulated pull requests.
- `project-n` has a model connection grant but no plan, so the Owner can request a plan conversation there ([ADR 0050](../decisions/0050-plan-conversations.md)).

Model, AWS, GitHub and charges are simulated; the certificate is self-signed for `localhost`. The demo is a preview, not evidence: it writes no report, and nothing it does counts toward any release check.

## Offline candidate gate

RC-09 (Owner decisions of 2026-12-03, [#53](https://github.com/ygtdmr/rolvya/issues/53)). The distributed binary deliberately refuses `serve` and offline configuration, so it can never supply evidence for an offline release candidate. Each domain therefore has two checks:

- `{domain}`: production only. It still requires evidence from the distributed binary (`installed_binary`) or, for the five live domains, external qualification. No offline run satisfies it.
- `{domain}.offline`, or `{domain}.offline-protocol` for a live domain: offline only. It requires either the installed offline journey (`installed_offline_binary`) or a CI result of the same commit (`continuous_integration`).

| Evidence | Domains |
| --- | --- |
| Installed offline journey (stages listed in each check's reference) | immutable DAG, worker lifecycle, independent verification, Git publication, human authentication, Owner approvals, financial hard budget, multi-account provider authority, restore/reconciliation, production operations; the offline protocols of AWS isolation, external charging bounds, email delivery, TLS/PKI and off-host recovery |
| CI result of the same commit | Rust/controller (**Rust checks**), dependency advisories (**Dependency audit**), CI/CodeQL (the three **Analyze** check runs of CodeQL default setup: actions, JavaScript/TypeScript, Rust), artifact reproducibility (the release job's independent rebuild and byte comparison), browser/accessibility (**Frontend checks**) |

The check `human-security-review` is required for the offline candidate and requires `human_review`. No tool run can demonstrate it. `offlineEvidenceComplete` is true when every other offline check is demonstrated. It is evidence for the Owner's review, not a release decision. `offlineReleaseCandidateQualified` therefore stays false in every tool report. The offline release candidate is qualified only when the Owner has recorded the review in [#86](https://github.com/ygtdmr/rolvya/issues/86) and has created the RC tag themself; `status.md` records that decision. `productionReleaseQualified` and `paidExecutionAuthorized` stay false.

On 2026-12-03 the Owner waived the human security review of RC-02 to RC-08 (#86). The waiver is recorded as a waiver, not as a passed review: `human-security-review` stays unverified in every report, and the offline release candidate depends on the Owner's explicit decision to create the RC tag.

The CI job **Offline candidate assessment** (`offline-candidate`) runs after the release job succeeds. It reads the head commit's CodeQL **Analyze** check runs for actions, JavaScript/TypeScript and Rust with a read-only `checks` token and waits for them up to 20 minutes; every completed run of each must be successful. (The first version read the **CodeQL** summary run, which exists only on pull requests, so the first `main` run counted CodeQL as missing.) Then `rolvya-release offline-candidate SOURCE` reads the outcomes of this workflow run's jobs. The command refuses outside GitHub Actions and when the workflow head differs from the checked-out commit. If the repository or secret gates did not pass, nothing counts. A successful release job counts as the journey result, because that job fails unless the installed journey passed on the build host and in the restricted container; the journey is not run again. The job uploads `offline-candidate.json`. It is an assessment, not one of the **Required checks**.

Limits: the environment of a CI job is the trust root, as for **Required checks**; a local run with copied variables is refused only by the GitHub Actions check, which any shell can set, and its report grants nothing. CI results are evidence about the source and the offline binary, not about the distributed binary. Browser/accessibility evidence is the automated frontend suite; physical devices and manual screen-reader certification stay outstanding.

## Remaining release domains

| Domain | Current blocker; component evidence is not an installed-system substitute |
| --- | --- |
| Rust/controller | Final-head repository/Rust/CI outcomes must accompany the candidate; source inspection alone is insufficient. |
| Immutable DAG | Frozen validation, atomic admission and R09 fixtures exist. RC-03 adds the Owner planner-draft → review → exact-action activation → control-loop hand-off path in an in-process installed-service fixture with a test-only synthetic planner ([installed Owner planning](installed-owner-planning.md)); admission there fails closed at provider verification until RC-04, and the installed journey runs it in the optimized offline binary (RC-05). |
| Worker lifecycle | RC-02: the production service also runs the R06/R08/R09 control loop in **closed** mode (admits nothing) with durable liveness, graceful stop and SIGKILL-tested restart; see [installed runtime](installed-runtime.md). RC-04 PR 1 adds the separate offline-validation binary, whose composition admits the first task through a verified offline provider connection ([offline-validation profile](offline-validation-profile.md)); the packaged production binary refuses offline configuration. The offline Fargate simulator, verifier and Git (RC-04) and the installed end-to-end journey with one consented retry (RC-05) run in the offline binary only. |
| Independent verification | Separate verifier/report/R09 fixtures and the installed offline journey exist; the offline verifier shares the host, so isolation remains unqualified. |
| Git publication | Private GitHub protocol fixtures exist; the installed offline journey publishes to a simulated GitHub. A test program published to a real protected repository, and an installed controller passed consent, inspection and webhooks in `read_only` mode ([evidence](https://github.com/ygtdmr/rolvya/issues/57#issuecomment-8187650681)). Publication from an installed controller remains absent. |
| Human authentication | Genuine library TLS/browser fixtures exist. In-process installed-service fixtures exercise real password login and project binding over the installed HTTPS listener (fixture PKI); packaged-binary/production PKI login remains unverified. |
| Owner approvals | Existing action-bound Owner authority remains mandatory; prefix enrollment cannot grant project or budget authority. RC-03 adds first plan activation as an exact Owner action and closes the legacy `owner_actor` plan path for human-bound projects. The browser cannot record an initial budget ceiling (`expectedVersion` 0 is refused). |
| Financial hard budget | Existing integer ledger and holds remain authoritative; no new billable gate opens. |
| Multi-account provider authority | Separate API/CLI connections remain; genuine account-specific permissions and hosted CLI eligibility remain absent. |
| AWS isolation | Static/SDK fixtures do not establish effective IAM/network/runtime containment. An [isolation test](../operations/aws-qualification.md#results) with a probe passed at AWS on 2026-12-30. A real worker, its identity proof and its path to the controller remain absent. |
| External charging bounds | Provider stopping/billing evidence remains absent; estimates are not enforceable bounds. |
| Restore/reconciliation | Actual encrypted prefix restore retains a permanent hold; external state is never assumed rolled back. |
| Email delivery | Synthetic signed delivery fixtures and the offline journey's loopback receiver are not genuine operational delivery or an identity issuer. |
| TLS/PKI | Production server requires public PKI and qualified persistent storage. Private CA constructors remain test-only; overlay/tmpfs is not certified controller storage. `check-tls`, `qualify-storage` and the certbot renewal hook exist ([runbook](../operations/public-tls-and-storage.md)); one real host behind a proxy and a CDN was qualified on 2026-12-29 ([evidence](https://github.com/ygtdmr/rolvya/issues/54#issuecomment-8185421203)). Certificate renewal by certbot was not used there. |
| Off-host recovery | Local fixture destinations, including the journey's separated drill directories, do not prove independent off-host custody. |
| Dependency advisories | Dependabot #1 (`aws-smithy-json`) is patched; the earlier `rsa` and bundled SQLite exceptions were removed on 2026-12-27 with SQLx 0.9.1. CI runs `cargo audit` in **Dependency audit**. See [dependency advisories](dependency-advisories.md). |
| CI/CodeQL | Only exact-head completed analyses count; skipped/missing jobs do not pass. |
| Artifact reproducibility | Independent clean-target rebuild and complete byte comparison are required, not two cache hits. |
| Browser/accessibility | Four-file CSP/PWA/browser gates remain; final icons, physical devices and manual screen-reader certification are outstanding. The protocol is [device and screen-reader certification](device-and-screen-reader-certification.md); no run is recorded. |
| Production operations | The project activity archive with signed checkpoints exists over local storage only (RC-06); the Owner chooses among allowed archive targets and approves resumable, bounded migration of its history, over local directories only (RC-07); the KEK rotates with retained versions (RC-08). Lawful expiry, source cleanup and independently protected or paid storage are not implemented; routine protected smoke requires Owner re-verification. |

Offline release candidate: on 2026-12-06 the Owner explicitly instructed the creation of the annotated tag `v0.1.0-rc.1` on `1b730b1` (main CI run `47363015262`, `offlineEvidenceComplete` true); the human security review ([#86](https://github.com/ygtdmr/rolvya/issues/86)) was waived by the Owner, not performed. No GitHub Release exists. Next dependencies are the production gates of [#62](https://github.com/ygtdmr/rolvya/issues/62). Production evidence from the distributed binary stays required. Real identity, mail, PKI, off-host storage, provider/IAM and financial qualification require separate authentic authorization/evidence. No live operation is authorized by this tooling.
