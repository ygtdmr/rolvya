use crate::{
    coverage,
    files::{Result, Tree, digest},
    gate::{self, Check, EvidenceKind, Outcome},
    manifest::{self, Manifest},
    process, sbom,
};
use serde_json::json;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

pub(crate) const DOMAINS: [&str; 20] = [
    "rust-controller",
    "immutable-dag",
    "worker-lifecycle",
    "independent-verification",
    "git-publication",
    "human-authentication",
    "owner-approvals",
    "financial-hard-budget",
    "multi-account-provider-authority",
    "aws-isolation",
    "external-charging-bounds",
    "restore-reconciliation",
    "email-delivery",
    "tls-pki",
    "off-host-recovery",
    "dependency-advisories",
    "ci-codeql",
    "artifact-reproducibility",
    "browser-accessibility",
    "production-operations",
];
const LIVE_DOMAINS: [&str; 5] = [
    "aws-isolation",
    "external-charging-bounds",
    "email-delivery",
    "tls-pki",
    "off-host-recovery",
];

pub(crate) fn write(root: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    if !crate::files::canonical(name) {
        return Err("invalid publication path".into());
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o400)
        .open(root.join(name))
        .map_err(|_| "candidate publication conflict")?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|_| "candidate publication failed")?;
    Ok(())
}
pub(crate) fn write_json(root: &Path, name: &str, value: &impl serde::Serialize) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|_| "serialization failed")?;
    bytes.push(b'\n');
    write(root, name, &bytes)
}

pub(crate) const JOURNEY: &str = "installed-offline-journey";
pub(crate) const REVIEW: &str = "human-security-review";
/// Evidence that the current process observed itself. Sealing observes none.
#[derive(Clone, Copy, Default)]
pub(crate) struct Observed {
    /// The installed offline journey passed on this commit.
    pub journey: bool,
    /// Successful jobs and check runs of this commit's CI workflow run.
    pub rust: bool,
    pub audit: bool,
    pub web: bool,
    pub codeql: bool,
    /// The release job's independent rebuild matched every distributed byte.
    pub reproducible: bool,
}
/// Journey stages that exercise a domain's offline check. Empty: CI evidence.
pub(crate) fn stages(id: &str) -> &'static [&'static str] {
    match id {
        "immutable-dag" => &["plan-draft-and-exact-activation"],
        "worker-lifecycle" => &[
            "independent-tasks-run-in-parallel",
            "transient-failure-not-retried-without-consent",
            "consented-retry-succeeds",
        ],
        "independent-verification" => &["independent-verification-and-acceptance"],
        "git-publication" => &["exact-byte-publication"],
        "human-authentication" => &[
            "password-login-and-binding",
            "email-sign-in-after-signed-offline-delivery",
        ],
        "owner-approvals" => &["owner-consents", "plan-draft-and-exact-activation"],
        "financial-hard-budget" => &["financial-reconciliation"],
        "multi-account-provider-authority" => {
            &["planning-denied-before-verified-provider", "owner-consents"]
        }
        "restore-reconciliation" => &[
            "key-rotated-and-older-backup-restored",
            "separated-recovery-drill-measured",
        ],
        "production-operations" => &[
            "activity-archived-signed-and-owner-readable",
            "activity-history-migrated-by-owner-approval",
            "orderly-stop-without-plaintext-credentials",
        ],
        "aws-isolation" => &[
            "independent-tasks-run-in-parallel",
            "consented-retry-succeeds",
        ],
        "external-charging-bounds" => &["financial-reconciliation"],
        "email-delivery" => &["email-sign-in-after-signed-offline-delivery"],
        "tls-pki" => &["installation-from-empty-disk", "password-login-and-binding"],
        "off-host-recovery" => &["separated-recovery-drill-measured"],
        _ => &[],
    }
}
/// What demonstrates a domain's offline check, and whether this process saw it.
fn offline(id: &str, o: Observed) -> (EvidenceKind, String, bool) {
    let ci = |job: &str, seen: bool| {
        (
            EvidenceKind::ContinuousIntegration,
            format!("CI workflow run of this commit: {job}"),
            seen,
        )
    };
    match id {
        "rust-controller" => ci("job Rust checks", o.rust),
        "dependency-advisories" => ci("job Dependency audit", o.audit),
        "ci-codeql" => ci("CodeQL Analyze check runs", o.codeql),
        "artifact-reproducibility" => ci(
            "job Release candidate assessment, independent rebuild byte comparison",
            o.reproducible,
        ),
        "browser-accessibility" => ci("job Frontend checks", o.web),
        _ => (
            EvidenceKind::InstalledOfflineBinary,
            format!(
                "installed offline journey stages: {}",
                stages(id).join(", ")
            ),
            o.journey,
        ),
    }
}
/// The sealed decision observes nothing. Only the process that ran the journey, or
/// the CI `offline-candidate` job of the same commit, observes evidence.
pub(crate) fn decision(commit: &str, o: Observed) -> gate::Decision {
    let check = |id: String,
                 seen: bool,
                 evidence: EvidenceKind,
                 offline: bool,
                 production: bool,
                 reference: String,
                 remaining: &'static str| Check {
        id,
        outcome: if seen {
            Outcome::Pass
        } else {
            Outcome::Unverified
        },
        evidence: if seen {
            evidence
        } else {
            EvidenceKind::SourceInspection
        },
        required_evidence: evidence,
        required_for_build: false,
        required_for_offline: offline,
        required_for_production: production,
        source_commit: commit.into(),
        reference,
        remaining: if seen { "none" } else { remaining },
    };
    let mut checks = vec![check(
        JOURNEY.into(),
        o.journey,
        EvidenceKind::InstalledOfflineBinary,
        true,
        true,
        "installed-journey report; docs/development/release-candidate-validation.md#installed-acceptance-and-release-decisions".into(),
        "installed-journey run",
    )];
    for id in [
        "locked-release-build",
        "browser-distribution",
        "sbom-license-inventory",
        "complete-payload",
    ] {
        checks.push(Check {
            id: id.into(),
            outcome: Outcome::Pass,
            evidence: EvidenceKind::Build,
            required_evidence: EvidenceKind::Build,
            required_for_build: true,
            required_for_offline: false,
            required_for_production: true,
            source_commit: commit.into(),
            reference: "SOURCE.json; MANIFEST.json; SBOM.spdx.json".into(),
            remaining: "none",
        });
    }
    for id in DOMAINS {
        let external = LIVE_DOMAINS.contains(&id);
        // Production needs the distributed binary or external qualification; the
        // offline candidate never satisfies it.
        checks.push(Check {
            id: id.into(),
            outcome: if external {
                Outcome::Blocked
            } else {
                Outcome::Unverified
            },
            evidence: EvidenceKind::SourceInspection,
            required_evidence: if external {
                EvidenceKind::ExternallyQualified
            } else {
                EvidenceKind::InstalledBinary
            },
            required_for_build: false,
            required_for_offline: false,
            required_for_production: true,
            source_commit: commit.into(),
            reference: "COVERAGE.json; docs/development/release-candidate-validation.md#remaining-release-domains".into(),
            remaining: if external {
                "external authorization"
            } else {
                "production qualification"
            },
        });
        let (evidence, reference, seen) = offline(id, o);
        checks.push(check(
            format!(
                "{id}.{}",
                if external {
                    "offline-protocol"
                } else {
                    "offline"
                }
            ),
            seen,
            evidence,
            true,
            false,
            reference,
            "offline-candidate CI job",
        ));
    }
    checks.push(check(
        REVIEW.into(),
        false,
        EvidenceKind::HumanReview,
        true,
        true,
        "https://github.com/ygtdmr/rolvya/issues/86".into(),
        "Owner review (#86) and Owner-created RC tag",
    ));
    gate::assess(commit, checks)
}
/// Job outcomes of this workflow run, for the checked-out commit only.
fn observe(commit: &str, var: impl Fn(&str) -> String) -> Result<Observed> {
    if var("ROLVYA_HEAD_SHA") != commit {
        return Err("workflow head differs from the checked-out source".into());
    }
    let ok = |k: &str| var(k) == "success";
    // Nothing counts if the repository or secret gates did not pass.
    let gates = ok("REPOSITORY") && ok("SECRETS");
    Ok(Observed {
        journey: gates && ok("RELEASE"),
        rust: gates && ok("RUST"),
        audit: gates && ok("AUDIT"),
        web: gates && ok("WEB"),
        codeql: gates && ok("CODEQL"),
        reproducible: gates && ok("RELEASE"),
    })
}
/// RC-09: the offline candidate assessment of the CI `offline-candidate` job. It
/// reads the outcomes of this workflow run's jobs from the environment, and only
/// inside GitHub Actions for the checked-out commit. The report grants nothing.
pub(crate) fn assess_ci(root: &Path) -> Result<serde_json::Value> {
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    if var("GITHUB_ACTIONS") != "true" {
        return Err("CI evidence exists only inside a GitHub Actions run".into());
    }
    let commit = process::clean(root)?;
    let observed = observe(&commit, var)?;
    let run = var("GITHUB_RUN_ID");
    if run.is_empty() || !run.bytes().all(|b| b.is_ascii_digit()) {
        return Err("workflow run identifier unavailable".into());
    }
    Ok(json!({
        "version":1,
        "sourceCommit":commit,
        "evidenceKind":"continuous_integration",
        "workflowRun":run,
        "decision":decision(&commit, observed),
        "productionReleaseQualified":false,
        "paidExecutionAuthorized":false,
        "limits":"Observed inside one CI workflow run of this commit. The journey ran on the optimized offline binary, not the distributed binary; model, AWS, GitHub, charges, mail and the identity issuer are simulated. offlineEvidenceComplete is evidence for the Owner's review; offline release qualification also needs the Owner's human security review (#86) and an Owner-created RC tag, which no tool run supplies.",
    }))
}

pub(crate) fn seal(root: &Path, dist: &Path) -> Result<String> {
    let commit = process::clean(root)?;
    let source_tree = Tree::open(root)?;
    let before = Tree::open(dist)?;
    let initial = before.inventory()?;
    if initial
        .iter()
        .filter(|e| !e.path.starts_with("web/"))
        .count()
        != 4
        || !manifest::web_complete(initial.iter().map(|e| e.path.as_str()))
        || initial.iter().any(|e| !manifest::payload_allowed(&e.path))
    {
        return Err("unexpected unsealed payload".into());
    }
    let source: serde_json::Value = serde_json::from_slice(&before.read("SOURCE.json", 16384)?)
        .map_err(|_| "invalid initial provenance")?;
    let binary = before.read("bin/rolvya-controller", crate::files::LIMIT)?;
    let binary_sha = digest(&binary);
    if source["commit"] != commit
        || source["binary_sha256"] != binary_sha
        || source["paid_execution_enabled"] != false
    {
        return Err("stale initial build provenance".into());
    }
    let target = std::env::var("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| root.join("target"));
    let expected = Tree::open(&target.join("release"))?.built_controller_hash()?;
    if expected != binary_sha {
        return Err("installed binary differs from built binary".into());
    }
    let built_web = Tree::open(&root.join("apps/web/dist"))?;
    for entry in initial.iter().filter(|e| e.path.starts_with("web/")) {
        if digest(&built_web.read(
            entry.path.strip_prefix("web/").ok_or("invalid web path")?,
            4 * 1024 * 1024,
        )?) != entry.sha256
        {
            return Err("packaged web differs from built web".into());
        }
    }
    let dynamic = process::output(
        root,
        "readelf",
        &[
            "--dynamic",
            dist.join("bin/rolvya-controller")
                .to_str()
                .ok_or("invalid binary path")?,
        ],
    )?;
    let mut native = Vec::new();
    for line in dynamic.lines().filter(|l| l.contains("(NEEDED)")) {
        let library = line
            .split('[')
            .nth(1)
            .and_then(|s| s.strip_suffix(']'))
            .ok_or("invalid native dependency metadata")?;
        if ![
            "libgcc_s.so.1",
            "libm.so.6",
            "libc.so.6",
            "ld-linux-x86-64.so.2",
            "libpthread.so.0",
            "librt.so.1",
            "libdl.so.2",
        ]
        .contains(&library)
        {
            return Err("unreviewed dynamic native dependency".into());
        }
        native.push(library.to_owned());
    }
    if native.is_empty() {
        return Err("native dependency inventory unavailable".into());
    }
    process::output(
        &root.join("apps/web"),
        "node",
        &[
            "scripts/verify-dist.mjs",
            dist.join("web").to_str().ok_or("invalid asset directory")?,
        ],
    )?;
    let created = process::output(root, "git", &["show", "-s", "--format=%cI", "HEAD"])?;
    // SPDX creation time is UTC; git's ISO commit date may have a non-UTC offset.
    let created = process::output(
        root,
        "date",
        &["-u", "-d", created.trim(), "+%Y-%m-%dT%H:%M:%SZ"],
    )?;
    let (sbom, notices) = sbom::generate(root, dist, &commit, created.trim())?;
    write_json(dist, "SBOM.spdx.json", &sbom)?;
    process::output(
        &root.join("apps/web"),
        "node",
        &[
            "scripts/verify-sbom.mjs",
            dist.join("SBOM.spdx.json")
                .to_str()
                .ok_or("invalid SBOM directory")?,
        ],
    )?;
    write(dist, "THIRD-PARTY-NOTICES.txt", notices.as_bytes())?;
    write(dist, "LICENSE", &source_tree.read("LICENSE", 32768)?)?;
    write_json(dist, "COVERAGE.json", &coverage::generate(root)?)?;
    let binary_path = dist.join("bin/rolvya-controller");
    let mut denials = Vec::new();
    for command in [
        "serve",
        "signup",
        "reset-password",
        "enable-billing",
        "launch-worker",
        "clear-restore-hold",
    ] {
        process::denied(
            &binary_path,
            &[command, "/nonexistent/rolvya-release-deny.json"],
        )?;
        denials.push(json!({"command":command,"outcome":"expected_denial","evidenceKind":"installed_binary_negative_only"}));
    }
    let report = decision(&commit, Observed::default());
    write_json(
        dist,
        "EVIDENCE.json",
        &json!({"version":1,"sourceCommit":commit,"binarySha256":binary_sha,"decision":report,"installedSmoke":denials,
        "outcomeVocabulary":[Outcome::Pass,Outcome::Fail,Outcome::Blocked,Outcome::NotApplicable,Outcome::Unverified],
        "evidenceVocabulary":[EvidenceKind::SourceInspection,EvidenceKind::Build,EvidenceKind::Component,EvidenceKind::ProtocolFixture,EvidenceKind::ContinuousIntegration,EvidenceKind::InstalledOfflineBinary,EvidenceKind::InstalledBinary,EvidenceKind::ExternallyQualified,EvidenceKind::HumanReview],
        "note":"Negative CLI smoke proves unsafe input denial, not a successful installed HTTPS/authentication/orchestration journey. Full-suite/CI outcomes are reported separately and must match this source head."}),
    )?;
    let rustc = process::output(root, "rustc", &["--version", "--verbose"])?;
    if !rustc.starts_with("rustc 1.99.1 ") || !rustc.contains("host: x86_64-unknown-linux-gnu") {
        return Err("unsupported release toolchain or target".into());
    }
    let node = process::output(root, "node", &["--version"])?;
    let npm = process::output(root, "npm", &["--version"])?;
    if !node.trim().starts_with("v24.") || npm.trim() != "11.21.3" {
        return Err("unsupported Node/npm toolchain".into());
    }
    if process::clean(root)? != commit {
        return Err("source changed during packaging".into());
    }
    fs::remove_file(dist.join("SOURCE.json")).map_err(|_| "initial provenance removal failed")?;
    write_json(
        dist,
        "SOURCE.json",
        &json!({"version":2,"candidate":"v0.1.0-rc.1","commit":commit,"target":"x86_64-unknown-linux-gnu","rustc":rustc.trim(),"node":node.trim(),"npm":npm.trim(),"cargoLockSha256":digest(&source_tree.read("Cargo.lock",1024*1024)?),"npmLockSha256":digest(&source_tree.read("apps/web/package-lock.json",2*1024*1024)?),"systemProvidedElfLibraries":native,"buildConfiguration":{"profile":"release","locked":true,"cargoFeatures":"controller defaults; SQLite only","nodeInstall":"ci --ignore-scripts --no-audit --no-fund","webMode":"production"},"binarySha256":binary_sha,"webAssets":initial.iter().filter(|f| f.path.starts_with("web/")).collect::<Vec<_>>(),"sbom":{"path":"SBOM.spdx.json","sha256":digest(&Tree::open(dist)?.read("SBOM.spdx.json",8*1024*1024)?)},"notices":"THIRD-PARTY-NOTICES.txt","evidence":"EVIDENCE.json","coverage":"COVERAGE.json","qualification":"build_candidate_only_offline_acceptance_incomplete","paid_execution_enabled":false,"productionReleaseQualified":false}),
    )?;
    for entry in fs::read_dir(dist).map_err(|_| "distribution unavailable")? {
        let path = entry.map_err(|_| "distribution unavailable")?.path();
        if path.is_file() {
            fs::set_permissions(path, fs::Permissions::from_mode(0o400))
                .map_err(|_| "candidate permissions failed")?;
        }
    }
    let files = Tree::open(dist)?.inventory()?;
    let manifest = Manifest {
        schema_version: 1,
        candidate: "v0.1.0-rc.1".into(),
        commit,
        target: "x86_64-unknown-linux-gnu".into(),
        paid_execution_enabled: false,
        files,
    };
    write_json(dist, "MANIFEST.json", &manifest)?;
    let sha = digest(&Tree::open(dist)?.read("MANIFEST.json", 65536)?);
    write(dist, "MANIFEST.sha256", format!("{sha}\n").as_bytes())?;
    manifest::verify(dist, &sha)?;
    fs::File::open(dist)
        .and_then(|f| f.sync_all())
        .map_err(|_| "directory sync failed")?;
    Ok(sha)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn all() -> Observed {
        Observed {
            journey: true,
            rust: true,
            audit: true,
            web: true,
            codeql: true,
            reproducible: true,
        }
    }
    fn find<'a>(r: &'a gate::Decision, id: &str) -> &'a Check {
        r.checks.iter().find(|c| c.id == id).unwrap()
    }
    #[test]
    fn assessment_contains_every_domain_and_never_equates_missing_evidence_with_success() {
        let r = decision(&"a".repeat(40), Observed::default());
        assert_eq!(r.checks.len(), 46);
        assert!(r.build_candidate_qualified);
        assert!(
            !r.offline_evidence_complete
                && !r.offline_release_candidate_qualified
                && !r.production_release_qualified
                && !r.paid_execution_authorized
        );
        for id in DOMAINS {
            let c = find(&r, id);
            assert!(!c.required_for_offline && c.required_for_production);
            assert_ne!(c.outcome, Outcome::Pass);
            let suffix = if LIVE_DOMAINS.contains(&id) {
                "offline-protocol"
            } else {
                "offline"
            };
            let o = find(&r, &format!("{id}.{suffix}"));
            assert!(o.required_for_offline && !o.required_for_production);
            assert_eq!(o.outcome, Outcome::Unverified);
        }
    }
    #[test]
    fn production_still_requires_the_distributed_binary_or_external_qualification() {
        let r = decision(&"a".repeat(40), all());
        for id in DOMAINS {
            let c = find(&r, id);
            assert_ne!(c.outcome, Outcome::Pass);
            assert!(matches!(
                c.required_evidence,
                EvidenceKind::InstalledBinary | EvidenceKind::ExternallyQualified
            ));
        }
        assert!(!r.production_release_qualified && !r.paid_execution_authorized);
    }
    #[test]
    fn every_observation_is_needed_and_none_is_sufficient_alone() {
        let commit = "a".repeat(40);
        let full = decision(&commit, all());
        assert!(full.build_candidate_qualified && full.offline_evidence_complete);
        // The human review is never supplied by a tool.
        assert!(!full.offline_release_candidate_qualified);
        let review = find(&full, REVIEW);
        assert!(review.required_for_offline && review.outcome == Outcome::Unverified);
        let without: [fn(&mut Observed); 6] = [
            |o| o.journey = false,
            |o| o.rust = false,
            |o| o.audit = false,
            |o| o.web = false,
            |o| o.codeql = false,
            |o| o.reproducible = false,
        ];
        for remove in without {
            let mut o = all();
            remove(&mut o);
            assert!(!decision(&commit, o).offline_evidence_complete);
        }
        // An executed journey alone closes only the journey-observed checks.
        let journey = decision(
            &commit,
            Observed {
                journey: true,
                ..Observed::default()
            },
        );
        assert!(!journey.offline_evidence_complete);
        for c in journey.checks.iter().filter(|c| c.required_for_offline) {
            assert_eq!(
                c.outcome == Outcome::Pass,
                c.required_evidence == EvidenceKind::InstalledOfflineBinary,
                "{}",
                c.id
            );
        }
    }
    #[test]
    fn missing_live_provider_evidence_is_separate_from_offline_system_acceptance() {
        let report = decision(&"a".repeat(40), all());
        for id in LIVE_DOMAINS {
            let live = find(&report, id);
            assert!(
                !live.required_for_offline,
                "live gate {id} cannot require a paid/external operation for offline acceptance"
            );
            assert_eq!(live.outcome, Outcome::Blocked);
            let offline = find(&report, &format!("{id}.offline-protocol"));
            assert!(offline.required_for_offline && offline.outcome == Outcome::Pass);
            assert_eq!(
                offline.required_evidence,
                EvidenceKind::InstalledOfflineBinary
            );
        }
    }
    #[test]
    fn every_journey_domain_names_existing_stages() {
        for id in DOMAINS {
            let (kind, _, _) = offline(id, Observed::default());
            assert_eq!(
                stages(id).is_empty(),
                kind == EvidenceKind::ContinuousIntegration,
                "{id}"
            );
            #[cfg(feature = "journey")]
            for stage in stages(id) {
                assert!(crate::journey::STAGES.contains(stage), "{id}: {stage}");
            }
        }
    }
    #[test]
    fn ci_observation_needs_the_same_commit_and_every_gate() {
        let commit = "a".repeat(40);
        let env = |name: &'static str, value: &'static str| {
            move |k: &str| -> String {
                if k == name {
                    value.into()
                } else if k == "ROLVYA_HEAD_SHA" {
                    "a".repeat(40)
                } else {
                    "success".into()
                }
            }
        };
        let full = observe(&commit, env("", "")).unwrap();
        assert!(decision(&commit, full).offline_evidence_complete);
        assert!(observe(&commit, env("ROLVYA_HEAD_SHA", "b")).is_err());
        for gate in ["REPOSITORY", "SECRETS"] {
            for value in ["failure", "skipped", "cancelled", ""] {
                let o = observe(&commit, env(gate, value)).unwrap();
                assert!(
                    !decision(&commit, o)
                        .checks
                        .iter()
                        .any(|c| c.outcome == Outcome::Pass && c.required_for_offline)
                );
            }
        }
        for job in ["RUST", "AUDIT", "WEB", "RELEASE", "CODEQL"] {
            let o = observe(&commit, env(job, "failure")).unwrap();
            assert!(!decision(&commit, o).offline_evidence_complete, "{job}");
        }
    }
    #[test]
    fn ci_assessment_refuses_outside_actions() {
        // Outside GitHub Actions the command refuses before reading anything else.
        if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
            assert!(assess_ci(Path::new(".")).is_err());
        }
    }
}
