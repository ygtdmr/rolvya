//! Exhaustive specification inventory. Source inspection is never an execution receipt.
use crate::files::{Result, Tree, digest};
use serde::Serialize;
use std::{collections::BTreeMap, path::Path};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Row {
    id: String,
    specification: String,
    text: String,
    classification: &'static str,
    source: &'static str,
    test_source: &'static str,
    evidence_level: &'static str,
    limitation: &'static str,
    /// Stages of the installed offline journey that exercise part of this row. The
    /// outcome of a run is only in that run's own report.
    installed_journey_stages: &'static [&'static str],
}

/// Rows that the installed offline journey exercises. Exercising a row is not
/// completing it: `classification` and `limitation` still apply.
pub(crate) fn journey(id: &str) -> &'static [&'static str] {
    const SETUP: &[&str] = &["installation-from-empty-disk", "password-login-and-binding"];
    const PLAN: &[&str] = &["plan-draft-and-exact-activation"];
    const PARALLEL: &[&str] = &[
        "independent-tasks-run-in-parallel",
        "dependent-task-waited-for-its-group",
    ];
    const GROUP: &[&str] = &[
        "independent-verification-and-acceptance",
        "dependent-task-waited-for-its-group",
    ];
    const RETRY: &[&str] = &[
        "transient-failure-not-retried-without-consent",
        "consented-retry-succeeds",
    ];
    const WORKERS: &[&str] = &[
        "independent-tasks-run-in-parallel",
        "consented-retry-succeeds",
    ];
    const GIT: &[&str] = &["exact-byte-publication"];
    const MONEY: &[&str] = &["financial-reconciliation"];
    const PROVIDER: &[&str] = &["planning-denied-before-verified-provider", "owner-consents"];
    const APPROVAL: &[&str] = &["owner-consents", "plan-draft-and-exact-activation"];
    const SECRETS: &[&str] = &["host-intakes", "orderly-stop-without-plaintext-credentials"];
    const AUDIT: &[&str] = &[
        "activity-archived-signed-and-owner-readable",
        "altered-activity-evidence-detected",
    ];
    const ROTATION: &[&str] = &["key-rotated-and-older-backup-restored"];
    const MIGRATION: &[&str] = &["activity-history-migrated-by-owner-approval"];
    const EMAIL: &[&str] = &["email-sign-in-after-signed-offline-delivery"];
    const PRIMARY: &[&str] = &[
        "installation-from-empty-disk",
        "password-login-and-binding",
        "email-sign-in-after-signed-offline-delivery",
    ];
    const DRILL: &[&str] = &["separated-recovery-drill-measured"];
    match id {
        "AC-115" | "AC-139" => EMAIL,
        "PR-025" => PRIMARY,
        "PR-035" | "AC-170" | "AC-171" | "AC-172" => DRILL,
        "AC-080" | "AC-082" => MIGRATION,
        "PR-024" | "AC-071" => AUDIT,
        "PR-036" | "AC-177" => ROTATION,
        "PR-001" => PLAN,
        "PR-002" | "AC-002" => RETRY,
        "PR-004" | "AC-004" => PARALLEL,
        "PR-016" | "AC-023" | "AC-024" => GROUP,
        "PR-006" | "PR-018" | "AC-027" => WORKERS,
        "PR-007" | "PR-019" | "AC-007" => GIT,
        "PR-008" | "PR-009" | "PR-017" => MONEY,
        "PR-010" => PROVIDER,
        "PR-012" | "PR-015" => SETUP,
        "PR-027" => APPROVAL,
        "PR-033" => SECRETS,
        _ => &[],
    }
}

fn mapping(n: usize) -> (&'static str, &'static str, &'static str, &'static str) {
    match n {
        1 => (
            "partially_implemented",
            "crates/persistence-sqlite/src/lib.rs",
            "crates/plan-validator/tests/validation.rs",
            "Frozen plan validation/activation exists; the installed journey runs a simulated main planner in the offline binary only, and no real model.",
        ),
        2..=5 | 11 | 16 | 20 => (
            "implemented_but_only_simulated",
            "crates/persistence-sqlite/src/orchestration/mod.rs",
            "crates/persistence-sqlite/tests/orchestration.rs",
            "Real SQLite component fixtures and the installed offline journey; the packaged production service does not compose the paid orchestration loop.",
        ),
        6 | 17 | 18 | 28 => (
            "partially_implemented",
            "crates/persistence-sqlite/src/controller_keys/worker_auth/aws_fargate/execution.rs",
            "crates/persistence-sqlite/src/controller_keys/worker_auth/https/tests_secure_aws.rs",
            "SDK/TLS fixtures establish protocol behavior, but ControllerService does not compose paid scheduler/worker execution. This is a code-integration gap in addition to absent effective AWS isolation, bounded billing and live authorization.",
        ),
        7 | 19 => (
            "implemented_but_only_simulated",
            "crates/persistence-sqlite/src/controller_keys/github_app.rs",
            "crates/persistence-sqlite/src/controller_keys/github_app/tests/coding/execution.rs",
            "Trusted remote-only publication is exercised through private HTTP fixtures; no live installation or protected-repository certification.",
        ),
        8 | 9 => (
            "implemented_but_only_simulated",
            "crates/persistence-sqlite/src/finance.rs",
            "crates/persistence-sqlite/tests/finance.rs",
            "Integer ledger/admission and Owner workflows are implemented; actual provider stopping and charging bounds are unqualified.",
        ),
        27 => (
            "implemented_but_only_simulated",
            "crates/persistence-sqlite/src/controller_keys/human_auth/sessions/owner.rs",
            "crates/persistence-sqlite/src/controller_keys/human_auth/sessions/owner/tests.rs",
            "Exact-action Owner authority has real SQLite/TLS fixtures; complete installed browser approval acceptance is not demonstrated by the operator CLI prefix.",
        ),
        10 => (
            "implemented_but_externally_unqualified",
            "crates/persistence-sqlite/src/controller_keys/provider_accounts.rs",
            "crates/persistence-sqlite/src/controller_keys/provider_accounts/tests/multiple_accounts.rs",
            "Account isolation and API/CLI separation are tested; real account/hosted CLI entitlement and quota evidence is missing.",
        ),
        12 | 15 => (
            "implemented_but_only_simulated",
            "crates/persistence-sqlite/src/lib.rs",
            "crates/persistence-sqlite/tests/recovery.rs",
            "SQLite/WAL and crash fixtures are real; installed complete system restoration remains unverified.",
        ),
        13 | 14 => (
            "partially_implemented",
            "Cargo.toml",
            ".github/scripts/ci.py",
            "Repository checks cover source/doc invariants; this source inspection is not a final-head CI execution receipt.",
        ),
        21..=23 | 25 | 26 => (
            "partially_implemented",
            "crates/persistence-sqlite/src/controller_keys/human_auth.rs",
            "crates/persistence-sqlite/src/controller_keys/operations/tests/tls.rs",
            "Real HumanAuth/session/governance fixtures; installed full identity journey, genuine enrollment issuer and operational email are not certified.",
        ),
        24 => (
            "partially_implemented",
            "crates/persistence-sqlite/src/controller_keys/activity.rs",
            "crates/persistence-sqlite/src/controller_keys/operations/tests/activity.rs",
            "Project activity is copied into a local archive with signed, hash-chained checkpoints, tamper verification and Owner retrieval. Owner selection among administrator-allowed targets and resumable, bounded migration of that history exist over local directories only. No independently protected storage adapter, lawful expiry, source cleanup or installation-wide event archive exists.",
        ),
        29..=32 | 37 => (
            "partially_implemented",
            "apps/web/src/app/App.tsx",
            "apps/web/tests/panel.spec.ts",
            "Working panel (one application bundle plus reviewed brand and locale files) and browser fixtures; installed release journey, final icons, physical devices and manual screen-reader certification remain unverified.",
        ),
        33..=36 => (
            "partially_implemented",
            "crates/persistence-sqlite/src/controller_keys.rs",
            "crates/persistence-sqlite/tests/secret_broker.rs",
            "Protected key, Broker, backup recovery and crash-safe KEK rotation with retained versions exist; the HMAC integrity root is not rotated, the human security review is not recorded here, and independent off-host custody is not established.",
        ),
        _ => unreachable!("closed requirement catalogue"),
    }
}

fn rows(root: &Path, file: &str, prefix: &str, count: usize) -> Result<Vec<Row>> {
    let bytes = Tree::open(root)?.read(file, 512 * 1024)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "invalid specification")?;
    let mut rows = BTreeMap::new();
    for line in text.lines() {
        let fields: Vec<_> = line.split('|').map(str::trim).collect();
        if fields.len() < 4 || !fields[1].starts_with(prefix) {
            continue;
        }
        let id = fields[1];
        let n: usize = id
            .strip_prefix(prefix)
            .ok_or("invalid criterion")?
            .parse()
            .map_err(|_| "invalid criterion")?;
        if n == 0 || n > count || id != format!("{prefix}{n:03}") {
            return Err("unexpected specification identity".into());
        }
        let requirement = if prefix == "PR-" {
            n
        } else {
            fields
                .iter()
                .rev()
                .find_map(|f| {
                    f.find("PR-")
                        .and_then(|p| f.get(p + 3..p + 6))
                        .and_then(|v| v.parse().ok())
                })
                .unwrap_or(match n {
                    18 | 22 => 18,
                    19 => 19,
                    20 | 21 => 8,
                    36 => 13,
                    41..=48 => 22,
                    49..=61 => 23,
                    62..=112 => 24,
                    113..=144 => 25,
                    145..=149 => 10,
                    150..=152 => 28,
                    153..=164 => 29,
                    165..=167 => 33,
                    168..=170 => 34,
                    171..=173 => 35,
                    174..=177 => 36,
                    178..=184 => 37,
                    _ => 1,
                })
        };
        if !(1..=37).contains(&requirement) {
            return Err("unknown requirement reference".into());
        }
        let (mut classification, mut source, mut test_source, mut limitation) =
            mapping(requirement);
        if prefix == "AC-" {
            if n == 14 {
                source = "crates/persistence-sqlite/src/controller_keys/secret_broker.rs";
                test_source = "crates/persistence-sqlite/src/controller_keys/github_app/tests/coding/proxy_tests.rs";
            }
            if n == 150 {
                classification = "implemented_but_only_simulated";
                source = "crates/persistence-sqlite/src/orchestration/mod.rs";
                test_source = "crates/persistence-sqlite/tests/orchestration.rs";
                limitation = "Real SQLite R06/R08/R09 synthetic dependency-aware component evidence; no live provider or installed scheduler composition is claimed.";
            }
            if matches!(n, 44 | 48 | 152) {
                classification = "explicitly_out_of_scope_under_approved_decision";
                limitation = "Federation/mobile voice are not mandatory v0.1; later remote providers follow AWS under ADRs 0033/0040/0041.";
            }
            if matches!(n, 70 | 83..=85) {
                classification = "missing_implementation";
                limitation = "Lawful expiry and source cleanup are not implemented; nothing in the activity archive is ever deleted.";
            }
            if matches!(n, 76..=82 | 86..=112) {
                source = "crates/persistence-sqlite/src/controller_keys/activity/storage.rs";
                test_source =
                    "crates/persistence-sqlite/src/controller_keys/operations/tests/migration.rs";
                limitation = "Owner target choice and resumable migration of the activity archive, with four attempts, 5/10/20-second waits, budget reservation and whole-manifest verification, are tested over local directories and in-memory fake providers. No real provider, independently protected target, provider billing evidence, provider-specific wait parsing or panel view exists.";
            }
            if n == 177 {
                source = "crates/persistence-sqlite/src/controller_keys/operations/rotation.rs";
                test_source =
                    "crates/persistence-sqlite/src/controller_keys/operations/tests/rotation.rs";
                limitation = "Rotation, retained versions and restore of older snapshots are tested with local fixtures and a local kit; a real independently held off-host kit and operator drill are not. The HMAC integrity root (version 1) is not rotated.";
            }
            if n == 151 {
                classification = "partially_implemented";
                limitation = "Installed scheduler/worker composition exists only in the offline binary, over a simulator, and no real AWS operation is authorized. Both implementation and external qualification remain required; fixtures cannot establish first-live-provider acceptance.";
            }
        }
        if !root.join(source).is_file() || !root.join(test_source).is_file() {
            return Err(format!("coverage source reference missing for {id}"));
        }
        if rows
            .insert(
                n,
                Row {
                    id: id.into(),
                    specification: file.into(),
                    text: fields[2..fields.len() - 1].join(" | "),
                    classification,
                    source,
                    test_source,
                    evidence_level: "source_inspection_not_a_test_execution_receipt",
                    limitation,
                    installed_journey_stages: journey(id),
                },
            )
            .is_some()
        {
            return Err("duplicate criterion".into());
        }
    }
    if rows.len() != count || !(1..=count).all(|n| rows.contains_key(&n)) {
        return Err("incomplete approved specification coverage".into());
    }
    Ok(rows.into_values().collect())
}

pub(crate) fn generate(root: &Path) -> Result<serde_json::Value> {
    let mut all = rows(root, "docs/product/requirements.md", "PR-", 37)?;
    all.extend(rows(
        root,
        "docs/product/acceptance-criteria.md",
        "AC-",
        184,
    )?);
    let specification_digest =
        digest(&Tree::open(root)?.read("docs/product/acceptance-criteria.md", 512 * 1024)?);
    Ok(
        serde_json::json!({"version":1,"criteriaSha256":specification_digest,"requirements":37,"acceptanceCriteria":184,"rows":all,"note":"Every row is a source assessment. Test-source links locate relevant fixtures and are not claims that the complete criterion passed. No missing mandatory implementation is waived."}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_approved_scope_is_exhaustive_and_missing_code_remains_visible() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let value = generate(root).unwrap();
        assert_eq!(value["rows"].as_array().unwrap().len(), 221);
        // Expiry, target choice and retry evidence are not exercised.
        for id in ["AC-070", "AC-076", "AC-112"] {
            assert!(journey(id).is_empty());
        }
        let mapped = value["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| !r["installedJourneyStages"].as_array().unwrap().is_empty())
            .count();
        assert_eq!(mapped, 35);
        #[cfg(feature = "journey")]
        {
            // Every named stage exists, and no stage is missing from the mapping.
            let mut used: Vec<_> = value["rows"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|r| r["installedJourneyStages"].as_array().unwrap().clone())
                .map(|s| s.as_str().unwrap().to_owned())
                .collect();
            used.sort();
            used.dedup();
            let mut stages: Vec<_> = crate::journey::STAGES.map(str::to_owned).to_vec();
            stages.sort();
            assert_eq!(used, stages);
        }
        for id in ["PR-001", "PR-024", "AC-177"] {
            let row = value["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .unwrap();
            assert_ne!(
                row["classification"],
                "implemented_and_independently_tested"
            );
        }
    }
}
