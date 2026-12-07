//! Installed acceptance of the optimized offline binary, on this host and in a
//! restricted container. This process builds the binary from the candidate's own
//! clean commit and runs the journey itself; no report or flag can be imported.
//! The offline binary is never distributed and the result grants no authority.
use crate::{
    candidate, coverage,
    files::{Result, Tree, digest},
    journey::{self, Inputs, STAGES},
    manifest, process,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const IMAGE: &str =
    "debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0";
const MEMORY: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Stage {
    stage: String,
    elapsed_ms: u64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Measured {
    stages: Vec<Stage>,
    service_peak_rss_kib: u64,
    /// Separated recovery drill: backup age when the restore began, and the time
    /// from empty directories to a verified, held restore.
    recovery_point_seconds: u64,
    recovery_time_ms: u64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Contained {
    run: Measured,
    memory_limit_bytes: u64,
    cgroup_peak_bytes: u64,
}
impl Measured {
    fn check(&self) -> Result<()> {
        if self.stages.len() != STAGES.len()
            || self.stages.iter().zip(STAGES).any(|(a, b)| a.stage != b)
            || self.service_peak_rss_kib == 0
            || self.recovery_time_ms == 0
        {
            return Err("incomplete installed journey".into());
        }
        Ok(())
    }
}
impl Contained {
    fn check(&self) -> Result<()> {
        self.run.check()?;
        if self.memory_limit_bytes != MEMORY
            || self.cgroup_peak_bytes == 0
            || self.cgroup_peak_bytes > MEMORY
        {
            return Err("container memory was not bounded and measured".into());
        }
        Ok(())
    }
}

/// Local preview only (`offline-demo`): runs until stopped and reports nothing.
pub(crate) fn demo(binary: &Path, web: &Path, port: &str) -> Result<()> {
    let port: u16 = port.parse().map_err(|_| "invalid port")?;
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|_| "demo runtime unavailable")?
        .block_on(journey::demo(
            &Inputs {
                binary,
                web: Some(web),
                app_key: None,
                require_no_network: false,
            },
            port,
            "Add request validation and tests to the public API",
        ))
}

fn execute(binary: &Path, web: &Path, key: &Path, require_no_network: bool) -> Result<Measured> {
    let report = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|_| "journey runtime unavailable")?
        .block_on(journey::run(&Inputs {
            binary,
            web: Some(web),
            app_key: Some(key.to_owned()),
            require_no_network,
        }))
        .map_err(|f| {
            // Only an explicit local diagnosis shows more than the stage.
            if std::env::var_os("ROLVYA_JOURNEY_DETAIL").is_some() {
                eprintln!("{}", f.detail);
            }
            format!(
                "installed journey failed at {} (diagnostics withheld)",
                f.stage
            )
        })?;
    let measured = Measured {
        stages: report
            .stages
            .into_iter()
            .map(|(stage, ms)| Stage {
                stage: stage.into(),
                elapsed_ms: u64::try_from(ms).unwrap_or(u64::MAX),
            })
            .collect(),
        service_peak_rss_kib: report.service_peak_rss_kib,
        recovery_point_seconds: report.drill.recovery_point_seconds,
        recovery_time_ms: u64::try_from(report.drill.recovery_time_millis).unwrap_or(u64::MAX),
    };
    measured.check()?;
    Ok(measured)
}
fn cgroup(name: &str) -> Result<u64> {
    fs::read_to_string(Path::new("/sys/fs/cgroup").join(name))
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .ok_or_else(|| "container memory control unavailable".into())
}
/// A refused write would prove nothing for an unprivileged user, so the mount
/// itself must be read-only. The last mount on `/` is the visible one.
fn read_only_root(mounts: &str) -> bool {
    mounts
        .lines()
        .filter_map(|l| {
            let mut fields = l.split_whitespace().skip(1);
            Some((fields.next()?, fields.nth(1)?))
        })
        .rfind(|(target, _)| *target == "/")
        .is_some_and(|(_, options)| options.split(',').any(|o| o == "ro"))
}
/// The container is what it claims to be, checked from inside.
fn restricted() -> Result<()> {
    let status = fs::read_to_string("/proc/self/status").map_err(|_| "process status")?;
    let field = |name: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .map(str::trim)
            .unwrap_or_default()
    };
    let release = fs::read_to_string("/etc/os-release").map_err(|_| "system release")?;
    let mounts = fs::read_to_string("/proc/self/mounts").map_err(|_| "mounts")?;
    if rustix::process::geteuid().is_root()
        || !release.lines().any(|l| l == "ID=debian")
        || field("NoNewPrivs:") != "1"
        // Always empty for this user when effective; the bounding set is not.
        || field("CapBnd:").bytes().any(|b| b != b'0')
        || !read_only_root(&mounts)
        || cgroup("memory.max")? != MEMORY
    {
        return Err("container is not restricted as required".into());
    }
    Ok(())
}
/// Entry point inside the container.
pub(crate) fn container(binary: &Path, web: &Path, key: &Path) -> Result<String> {
    restricted()?;
    let run = execute(binary, web, key, true)?;
    let contained = Contained {
        run,
        memory_limit_bytes: cgroup("memory.max")?,
        cgroup_peak_bytes: cgroup("memory.peak")?,
    };
    contained.check()?;
    serde_json::to_string(&contained).map_err(|_| "report serialization failed".into())
}

fn text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| "invalid path".into())
}
/// Builds the optimized offline binary from the candidate's exact clean commit.
fn build(root: &Path, commit: &str, target: &Path) -> Result<PathBuf> {
    if process::clean(root)? != commit {
        return Err("journey source differs from the candidate".into());
    }
    process::output(
        root,
        "cargo",
        &[
            "build",
            "--release",
            "--locked",
            "-p",
            "rolvya-controller",
            "--features",
            "offline-validation",
            "--bin",
            "rolvya-controller-offline",
            "--target-dir",
            text(target)?,
        ],
    )?;
    if process::clean(root)? != commit {
        return Err("source changed during the journey build".into());
    }
    Ok(target.join("release/rolvya-controller-offline"))
}
fn run_container(this: &Path, binary: &Path, web: &Path, key: &Path) -> Result<Contained> {
    let user = format!(
        "{}:{}",
        rustix::process::geteuid().as_raw(),
        rustix::process::getegid().as_raw()
    );
    // The image is fetched before the run; the run itself has no network.
    let present = Command::new("docker")
        .args(["image", "inspect", IMAGE])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !present {
        process::output(Path::new("/"), "docker", &["pull", "--quiet", IMAGE])?;
    }
    let mut command = Command::new("docker");
    command.args([
        "run",
        "--rm",
        "--network",
        "none",
        "--read-only",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        "--user",
        &user,
        "--memory",
        "2g",
        "--memory-swap",
        "2g",
        "--pids-limit",
        "256",
        "--tmpfs",
        "/tmp:mode=1777,size=512m",
    ]);
    for (from, to) in [
        (this, "/acceptance/rolvya-release"),
        (binary, "/acceptance/rolvya-controller-offline"),
        (web, "/acceptance/web"),
        (key, "/acceptance/app.pem"),
    ] {
        command.args([
            "--mount",
            &format!("type=bind,src={},dst={to},readonly", text(from)?),
        ]);
    }
    if std::env::var_os("ROLVYA_JOURNEY_DETAIL").is_some() {
        command.args(["--env", "ROLVYA_JOURNEY_DETAIL=1"]);
        command.stderr(Stdio::inherit());
    } else {
        command.stderr(Stdio::null());
    }
    let out = command
        .args([
            IMAGE,
            "/acceptance/rolvya-release",
            "journey-container",
            "/acceptance/rolvya-controller-offline",
            "/acceptance/web",
            "/acceptance/app.pem",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "container runtime unavailable")?;
    if !out.status.success() || out.stdout.len() > 65536 {
        return Err("installed journey failed in the container (diagnostics withheld)".into());
    }
    let contained: Contained =
        serde_json::from_slice(&out.stdout).map_err(|_| "invalid container report")?;
    contained.check()?;
    Ok(contained)
}

pub(crate) fn run(root: &Path, dist: &Path, sha: &str) -> Result<Value> {
    let manifest = manifest::verify(dist, sha)?;
    if rustix::process::geteuid().is_root() {
        return Err("installed journey requires a dedicated non-root build-host identity".into());
    }
    let this = std::env::current_exe().map_err(|_| "tool path unavailable")?;
    // Its own target directory, never the one that built the distribution.
    let target = this
        .parent()
        .and_then(Path::parent)
        .ok_or("tool path unavailable")?;
    let binary = build(root, &manifest.commit, target)?;
    let sha_of = |path: &Path| -> Result<String> {
        Ok(digest(&fs::read(path).map_err(|_| "binary unavailable")?))
    };
    let offline = sha_of(&binary)?;
    let distributed = manifest
        .files
        .iter()
        .find(|e| e.path == "bin/rolvya-controller")
        .ok_or("missing controller")?
        .sha256
        .clone();
    if offline == distributed {
        return Err("the offline binary must not be the distributed binary".into());
    }
    let work = tempfile::tempdir().map_err(|_| "fixture directory unavailable")?;
    let key = work.path().join("app.pem");
    process::output(
        work.path(),
        "openssl",
        &[
            "genpkey",
            "-algorithm",
            "RSA",
            "-pkeyopt",
            "rsa_keygen_bits:2048",
            "-out",
            text(&key)?,
        ],
    )?;
    let web = dist.join("web");
    let host = execute(&binary, &web, &key, false)?;
    let contained = run_container(&this, &binary, &web, &key)?;
    if sha_of(&binary)? != offline || process::clean(root)? != manifest.commit {
        return Err("journey inputs changed during the run".into());
    }
    manifest::verify(dist, sha)?;
    let sealed: Value =
        serde_json::from_slice(&Tree::open(dist)?.read("COVERAGE.json", 4 * 1024 * 1024)?)
            .map_err(|_| "invalid sealed coverage")?;
    if sealed != coverage::generate(root)? {
        return Err("sealed coverage differs from its source".into());
    }
    let rows: Vec<Value> = sealed["rows"]
        .as_array()
        .ok_or("invalid sealed coverage")?
        .iter()
        .filter(|r| {
            r["installedJourneyStages"]
                .as_array()
                .is_some_and(|s| !s.is_empty())
        })
        .map(|r| json!({"id":r["id"],"classification":r["classification"],"stages":r["installedJourneyStages"],"outcome":"exercised"}))
        .collect();
    Ok(json!({
        "version":1,
        "evidenceKind":"installed_offline_binary",
        "sourceCommit":manifest.commit,
        "manifestSha256":sha,
        "offlineBinarySha256":offline,
        "distributedBinarySha256":distributed,
        "offlineBinaryIsDistributed":false,
        "installedAcceptancePresent":true,
        "host":host,
        "container":{
            "image":IMAGE,
            "network":"none",
            "readOnly":true,
            "nonRoot":true,
            "memoryLimitBytes":contained.memory_limit_bytes,
            "cgroupPeakBytes":contained.cgroup_peak_bytes,
            "run":contained.run,
        },
        "coverage":rows,
        "decision":candidate::decision(&manifest.commit, candidate::Observed { journey: true, ..Default::default() }),
        "productionReleaseQualified":false,
        "paidExecutionAuthorized":false,
        "limits":"One run per environment of an optimized offline-validation binary built from the same commit. It is not the distributed binary. Model, AWS, GitHub, charges and the human identity issuer are simulated. Exercised rows are not completed criteria. The cgroup peak includes the harness, page cache and the temporary filesystem; it is one measurement, not a capacity guarantee. Mail is a loopback receiver with its own trust anchor and a simulated delivery signer, not a provider. The recovery drill keeps the backup copy and the kit in two separate local directories; that is not off-host custody, and its recovery point and time are one measurement.",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn measured() -> Measured {
        Measured {
            stages: STAGES
                .map(|s| Stage {
                    stage: s.into(),
                    elapsed_ms: 1,
                })
                .into(),
            service_peak_rss_kib: 1,
            recovery_point_seconds: 0,
            recovery_time_ms: 1,
        }
    }
    #[test]
    fn only_a_complete_ordered_and_measured_run_is_accepted() {
        assert!(measured().check().is_ok());
        let mut missing = measured();
        missing.stages.pop();
        let mut reordered = measured();
        reordered.stages.swap(0, 1);
        let mut unmeasured = measured();
        unmeasured.service_peak_rss_kib = 0;
        let mut undrilled = measured();
        undrilled.recovery_time_ms = 0;
        for bad in [missing, reordered, unmeasured, undrilled] {
            assert!(bad.check().is_err());
        }
    }
    #[test]
    fn a_container_run_must_be_bounded_and_measured() {
        let contained = |limit, peak| Contained {
            run: measured(),
            memory_limit_bytes: limit,
            cgroup_peak_bytes: peak,
        };
        assert!(contained(MEMORY, 1).check().is_ok());
        for (limit, peak) in [(MEMORY * 2, 1), (MEMORY, 0), (MEMORY, MEMORY + 1)] {
            assert!(contained(limit, peak).check().is_err());
        }
        let mut extra = serde_json::to_value(contained(MEMORY, 1)).unwrap();
        extra["accepted"] = json!(true);
        assert!(serde_json::from_value::<Contained>(extra).is_err());
    }
    #[test]
    fn only_a_read_only_mount_of_the_root_counts() {
        let root =
            |options: &str| format!("proc /proc proc ro 0 0\noverlay / overlay {options} 0 0\n");
        assert!(read_only_root(&root("ro,relatime")));
        for writable in ["rw,relatime", "rw,errors=remount-ro", "relatime"] {
            assert!(!read_only_root(&root(writable)), "{writable}");
        }
        let covered = root("ro") + &root("rw");
        assert!(!read_only_root(&covered));
        assert!(!read_only_root("proc /proc proc ro 0 0\n"));
    }
    #[test]
    fn an_unrestricted_environment_is_refused() {
        // The test environment is neither Debian-restricted nor memory-bounded.
        assert!(restricted().is_err());
    }
}
