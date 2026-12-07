use crate::files::{Entry, Result, Tree, digest};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Manifest {
    pub schema_version: u32,
    pub candidate: String,
    pub commit: String,
    pub target: String,
    pub paid_execution_enabled: bool,
    pub files: Vec<Entry>,
}

pub(crate) fn payload_allowed(path: &str) -> bool {
    matches!(
        path,
        "bin/rolvya-controller"
            | "config/deployment.example.json"
            | "systemd/rolvya.service"
            | "SOURCE.json"
            | "SBOM.spdx.json"
            | "LICENSE"
            | "THIRD-PARTY-NOTICES.txt"
            | "EVIDENCE.json"
            | "COVERAGE.json"
    ) || path
        .strip_prefix("web/")
        .is_some_and(|name| web_asset(name) && crate::files::canonical(path))
}

/// Browser files the controller serves (ADR 0051): the three fixed shell
/// files, one entry script and one stylesheet, lazy chunks, self-hosted fonts,
/// reviewed brand SVGs and locale catalogs.
/// Mirrors the controller's `asset_kind` allowlist; sizes are checked there.
pub(crate) fn web_asset(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 96
        || name.starts_with('.')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return false;
    }
    matches!(name, "index.html" | "sw.js" | "manifest.webmanifest")
        || (name.starts_with("app.") && (name.ends_with(".js") || name.ends_with(".css")))
        || (name.starts_with("chunk-") && name.ends_with(".js"))
        || (name.starts_with("font-") && name.ends_with(".woff2"))
        || (name.starts_with("rolvya-") && name.ends_with(".svg"))
        || name
            .strip_prefix("locale-")
            .and_then(|r| r.strip_suffix(".json"))
            .is_some_and(|r| {
                let b = r.as_bytes();
                b.len() == 15
                    && b[..2].iter().all(u8::is_ascii_lowercase)
                    && b[2] == b'.'
                    && b[3..]
                        .iter()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
            })
}

/// The controller accepts 5 to 128 browser files with exactly one entry
/// script and one stylesheet (ADR 0051).
pub(crate) fn web_complete<'a>(paths: impl Iterator<Item = &'a str>) -> bool {
    let web: Vec<&str> = paths.filter_map(|p| p.strip_prefix("web/")).collect();
    let entries = |ext: &str| {
        web.iter()
            .filter(|n| n.starts_with("app.") && n.ends_with(ext))
            .count()
    };
    (5..=128).contains(&web.len())
        && entries(".js") == 1
        && entries(".css") == 1
        && ["index.html", "sw.js", "manifest.webmanifest"]
            .iter()
            .all(|f| web.contains(f))
}

fn valid(m: &Manifest) -> bool {
    let paths: BTreeSet<_> = m.files.iter().map(|f| f.path.as_str()).collect();
    m.schema_version == 1
        && m.candidate == "v0.1.0-rc.1"
        && !m.paid_execution_enabled
        && m.target == "x86_64-unknown-linux-gnu"
        && m.commit.len() == 40
        && m.commit
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        && paths.len() == m.files.len()
        && paths.iter().all(|p| payload_allowed(p))
        && web_complete(paths.iter().copied())
        && paths.iter().filter(|p| !p.starts_with("web/")).count() == 9
        && [
            "bin/rolvya-controller",
            "SOURCE.json",
            "SBOM.spdx.json",
            "EVIDENCE.json",
            "COVERAGE.json",
            "LICENSE",
            "THIRD-PARTY-NOTICES.txt",
            "config/deployment.example.json",
            "systemd/rolvya.service",
            "web/index.html",
            "web/sw.js",
            "web/manifest.webmanifest",
        ]
        .iter()
        .all(|p| paths.contains(p))
        && m.files.iter().all(|f| {
            f.mode
                == if f.path == "bin/rolvya-controller" {
                    0o500
                } else {
                    0o400
                }
        })
}

pub(crate) fn verify(root: &Path, expected_manifest: &str) -> Result<Manifest> {
    let tree = Tree::open(root)?;
    let raw = tree.read("MANIFEST.json", 65536)?;
    if digest(&raw) != expected_manifest {
        return Err("manifest commitment mismatch".into());
    }
    let manifest: Manifest = serde_json::from_slice(&raw).map_err(|_| "invalid manifest")?;
    if !valid(&manifest) {
        return Err("unsupported or incomplete manifest".into());
    }
    if tree.read("MANIFEST.sha256", 65)? != format!("{expected_manifest}\n").as_bytes() {
        return Err("detached manifest digest mismatch".into());
    }
    let inventory = tree.inventory()?;
    let payload: Vec<_> = inventory
        .iter()
        .filter(|e| !matches!(e.path.as_str(), "MANIFEST.json" | "MANIFEST.sha256"))
        .cloned()
        .collect();
    if inventory.len() != payload.len() + 2
        || payload != manifest.files
        || inventory.iter().any(|f| {
            matches!(f.path.as_str(), "MANIFEST.json" | "MANIFEST.sha256") && f.mode != 0o400
        })
    {
        return Err("distribution inventory mismatch".into());
    }
    Ok(manifest)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    pub(crate) fn fixture(root: &Path) -> String {
        fixture_with_chunks(root, 0)
    }
    /// The fixture with `chunks` more lazy browser chunks (ADR 0051).
    pub(crate) fn fixture_with_chunks(root: &Path, chunks: usize) -> String {
        fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
        for p in ["bin", "web", "config", "systemd"] {
            fs::create_dir(root.join(p)).unwrap();
            fs::set_permissions(root.join(p), fs::Permissions::from_mode(0o700)).unwrap();
        }
        for p in [
            "bin/rolvya-controller",
            "web/index.html",
            "web/sw.js",
            "web/manifest.webmanifest",
            "web/app.abc.js",
            "web/app.abc.css",
            "web/chunk-Ab1_-xyz.js",
            "web/font-Ab1_-xyz.woff2",
            "web/rolvya-mark.Ab1_-xyz.svg",
            "web/locale-tr.0123456789ab.json",
            "config/deployment.example.json",
            "systemd/rolvya.service",
            "SOURCE.json",
            "SBOM.spdx.json",
            "LICENSE",
            "THIRD-PARTY-NOTICES.txt",
            "EVIDENCE.json",
            "COVERAGE.json",
        ] {
            fs::write(root.join(p), b"fixture").unwrap();
            fs::set_permissions(
                root.join(p),
                fs::Permissions::from_mode(if p.starts_with("bin/") { 0o500 } else { 0o400 }),
            )
            .unwrap();
        }
        for i in 0..chunks {
            let p = root.join(format!("web/chunk-extra{i:03}.js"));
            fs::write(&p, b"fixture").unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o400)).unwrap();
        }
        let files = Tree::open(root).unwrap().inventory().unwrap();
        let m = Manifest {
            schema_version: 1,
            candidate: "v0.1.0-rc.1".into(),
            commit: "a".repeat(40),
            target: "x86_64-unknown-linux-gnu".into(),
            paid_execution_enabled: false,
            files,
        };
        let bytes = serde_json::to_vec(&m).unwrap();
        let sha = digest(&bytes);
        pause("payload");
        fs::write(root.join("MANIFEST.json"), bytes).unwrap();
        pause("manifest");
        fs::write(root.join("MANIFEST.sha256"), format!("{sha}\n")).unwrap();
        for p in ["MANIFEST.json", "MANIFEST.sha256"] {
            fs::set_permissions(root.join(p), fs::Permissions::from_mode(0o400)).unwrap();
        }
        sha
    }

    fn pause(stage: &str) {
        if std::env::var("ROLVYA_RELEASE_CRASH_STAGE").as_deref() == Ok(stage) {
            let marker = std::env::var("ROLVYA_RELEASE_CRASH_MARKER").unwrap();
            fs::write(marker, b"at boundary").unwrap();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }

    #[test]
    fn publication_crash_child() {
        if let Ok(root) = std::env::var("ROLVYA_RELEASE_CRASH_ROOT") {
            fixture(Path::new(&root));
        }
    }

    #[test]
    fn sigkill_partial_publication_never_becomes_a_verified_candidate() {
        use std::{
            process::{Command, Stdio},
            time::{Duration, Instant},
        };
        let baseline = tempfile::tempdir().unwrap();
        let sha = fixture(baseline.path());
        for stage in ["payload", "manifest"] {
            let root = tempfile::tempdir().unwrap();
            let marker = root.path().join("boundary");
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "manifest::tests::publication_crash_child"])
                .env("ROLVYA_RELEASE_CRASH_ROOT", root.path())
                .env("ROLVYA_RELEASE_CRASH_MARKER", &marker)
                .env("ROLVYA_RELEASE_CRASH_STAGE", stage)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let start = Instant::now();
            while !marker.exists() {
                if start.elapsed() > Duration::from_secs(5) {
                    let _ = child.kill();
                    panic!("child did not reach publication boundary");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            child.kill().unwrap();
            assert!(!child.wait().unwrap().success());
            fs::remove_file(marker).unwrap();
            assert!(verify(root.path(), &sha).is_err());
            // Fresh inspection must not repair or invent the missing digest/manifest.
            assert!(verify(root.path(), &sha).is_err());
        }
    }

    #[test]
    fn complete_manifest_and_external_digest_are_required() {
        let d = tempfile::tempdir().unwrap();
        let sha = fixture(d.path());
        assert!(verify(d.path(), &sha).is_ok());
        assert!(verify(d.path(), &"0".repeat(64)).is_err());
    }

    #[test]
    fn extra_missing_changed_or_executable_payload_is_rejected() {
        for mutation in 0..5 {
            let d = tempfile::tempdir().unwrap();
            let sha = fixture(d.path());
            match mutation {
                0 => fs::write(d.path().join("unexpected"), b"x").unwrap(),
                1 => fs::remove_file(d.path().join("web/index.html")).unwrap(),
                2 => {
                    let p = d.path().join("web/index.html");
                    fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
                    fs::write(p, b"changed").unwrap();
                }
                3 => fs::set_permissions(
                    d.path().join("web/app.abc.js"),
                    fs::Permissions::from_mode(0o500),
                )
                .unwrap(),
                _ => fs::create_dir(d.path().join("extra")).unwrap(),
            }
            assert!(verify(d.path(), &sha).is_err(), "mutation {mutation}");
        }
    }

    #[test]
    fn web_asset_accepts_code_split_names() {
        for ok in [
            "app.Fr_gu-6D.css",
            "chunk-Fr_gu-6D.js",
            "font-Fr_gu-6D.woff2",
        ] {
            assert!(web_asset(ok), "{ok}");
        }
    }
    #[test]
    fn browser_payload_follows_the_controller_allowlist() {
        for ok in [
            "index.html",
            "sw.js",
            "manifest.webmanifest",
            "app.Fr_gu-6D.js",
            "rolvya-app-icon.59ca4fbc8fa8.svg",
            "locale-ja.09e65083f481.json",
        ] {
            assert!(web_asset(ok), "{ok}");
        }
        for bad in [
            "",
            ".sw.js",
            "style.css",
            "vendor.js",
            "rolvya-mark.png",
            "locale-tr.json",
            "locale-tur.0123456789ab.json",
            "locale-tr.0123456789AB.json",
            "brand/rolvya-mark.svg",
            "app.a b.js",
            "chunk.js",
            "app.css.map",
            "font.ttf",
            "font-a.woff",
        ] {
            assert!(!web_asset(bad), "{bad}");
        }
        let shell = ["web/index.html", "web/sw.js", "web/manifest.webmanifest"];
        let with = |extra: &[&'static str]| {
            shell
                .iter()
                .copied()
                .chain(extra.iter().copied())
                .collect::<Vec<_>>()
        };
        let app = ["web/app.a.js", "web/app.a.css"];
        assert!(web_complete(with(&app).into_iter()));
        assert!(!web_complete(with(&[]).into_iter()));
        assert!(
            !web_complete(with(&["web/app.a.js"]).into_iter()),
            "a stylesheet is required"
        );
        assert!(!web_complete(
            with(&["web/app.a.js", "web/app.b.js", "web/app.a.css"]).into_iter()
        ));
        assert!(!web_complete(
            with(&["web/app.a.js", "web/app.a.css", "web/app.b.css"]).into_iter()
        ));
        assert!(!web_complete(shell[1..].iter().copied().chain(app)));
        let many: Vec<String> = (0..124).map(|i| format!("web/chunk-{i}.js")).collect();
        let mut paths = with(&app);
        paths.extend(many.iter().map(String::as_str));
        assert!(
            !web_complete(paths.into_iter()),
            "129 files exceed the controller limit"
        );
        let mut paths = with(&app);
        paths.extend(many[1..].iter().map(String::as_str));
        assert!(web_complete(paths.into_iter()), "128 files are allowed");
    }
}
