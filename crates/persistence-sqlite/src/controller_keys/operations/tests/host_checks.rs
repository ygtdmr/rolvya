//! PROD-01 host checks: certificate files before a restart, and storage evidence.
use super::super::host_checks::{RENEWAL_WINDOW_SECONDS, directory, mount, sqlite_ok};
use super::*;

const MOUNTINFO: &str = "\
22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw,errors=remount-ro
30 22 8:2 / /var/lib rw,noatime shared:2 - xfs /dev/sda2 rw,nobarrier
31 22 8:3 / /srv/my\\040disk rw,relatime - btrfs /dev/sda3 rw,ssd
32 30 0:40 / /var/lib/rolvya-scratch rw,nosuid - tmpfs tmpfs rw,size=1024k
33 22 8:4 / /mnt/ro ro,relatime - ext4 /dev/sda4 ro
";

#[test]
fn the_longest_mount_point_decides_type_and_options() {
    let (kind, options) = mount(MOUNTINFO, Path::new("/var/lib/rolvya")).unwrap();
    assert_eq!(kind, "xfs");
    assert!(options.contains(&"nobarrier".to_owned()));
    assert!(options.contains(&"noatime".to_owned()));
    assert_eq!(
        mount(MOUNTINFO, Path::new("/var/lib/rolvya-scratch/x"))
            .unwrap()
            .0,
        "tmpfs"
    );
    // A sibling whose name only shares a prefix is not inside that mount.
    assert_eq!(
        mount(MOUNTINFO, Path::new("/var/library")).unwrap().0,
        "ext4"
    );
    assert_eq!(
        mount(MOUNTINFO, Path::new("/srv/my disk/backups"))
            .unwrap()
            .0,
        "btrfs"
    );
    assert_eq!(mount(MOUNTINFO, Path::new("/srv/my")).unwrap().0, "ext4");
    assert!(
        mount(MOUNTINFO, Path::new("/mnt/ro/data"))
            .unwrap()
            .1
            .contains(&"ro".to_owned())
    );
    assert!(mount("garbage", Path::new("/")).is_none());
}

#[tokio::test]
async fn storage_probe_reports_each_directory_and_leaves_no_probe_files() {
    let f = Fixture::new().await;
    f.initialize().await;
    let report = HostOperator::qualify_storage(&f.config).await.unwrap();
    assert_eq!(report.version, 1);
    assert!(!report.power_loss_verified);
    let roles: Vec<_> = report.directories.iter().map(|d| d.role).collect();
    assert_eq!(
        roles,
        [
            "database",
            "custody",
            "scratch",
            "backup_destination",
            "backup_key"
        ]
    );
    let dirs = [
        f.config.database.parent().unwrap(),
        f.config.custody.as_path(),
        f.config.scratch.as_path(),
        f.config.backup_destination.as_path(),
        f.config.backup_key.parent().unwrap(),
    ];
    for (check, dir) in report.directories.iter().zip(dirs) {
        // The verdict follows what this host really is; a test host may use any filesystem.
        let persistent = files::PrivateDirectory::open(dir)
            .unwrap()
            .persistent()
            .unwrap();
        assert_eq!(check.persistent, persistent, "{}", check.role);
        assert!(check.filesystem.is_some(), "{}", check.role);
        assert_eq!(
            check.ok,
            persistent && check.unsafe_options.is_empty(),
            "{}",
            check.role
        );
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name();
            assert!(
                !name.to_string_lossy().contains("storage-probe"),
                "{} left {name:?}",
                check.role
            );
        }
    }
    assert!(report.sqlite_wal.ok);
    assert_eq!(report.sqlite_wal.journal_mode, "wal");
    assert!(report.sqlite_wal.synchronous_full);
    assert_eq!(
        report.qualified,
        report.directories.iter().all(|d| d.ok) && report.sqlite_wal.ok
    );
    // The probe changed nothing the controller relies on.
    f.op.store.check_integrity().await.unwrap();
    f.op.close().await;
}

#[tokio::test]
async fn certificate_check_refuses_a_private_chain_and_missing_files() {
    let f = Fixture::new().await;
    // No certificate files yet.
    assert!(HostOperator::check_tls(&f.config).is_err());
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["control.example.org".to_owned()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    write_private(&f.config.certificate_chain[0], cert.der());
    write_private(&f.config.tls_key, &key.serialize_der());
    // Readable, well-formed and matching, but not publicly trusted: `serve` would refuse it.
    assert_eq!(
        HostOperator::check_tls(&f.config).err(),
        Some(OperationError::Unauthorized)
    );
    assert_eq!(RENEWAL_WINDOW_SECONDS, 30 * 86400);
    f.op.close().await;
}

#[tokio::test]
async fn an_unsafe_mount_option_or_unknown_mount_fails_the_directory() {
    let f = Fixture::new().await;
    let dir = f.config.scratch.as_path();
    let safe = directory("scratch", dir, "1 0 8:1 / / rw - ext4 /dev/x rw\n").unwrap();
    let unsafe_mount = directory(
        "scratch",
        dir,
        "1 0 8:1 / / rw - ext4 /dev/x rw,nobarrier\n",
    )
    .unwrap();
    assert_eq!(unsafe_mount.unsafe_options, ["nobarrier"]);
    assert!(!unsafe_mount.ok);
    let read_only = directory("scratch", dir, "1 0 8:1 / / ro - ext4 /dev/x ro\n").unwrap();
    assert!(!read_only.ok);
    let unknown = directory("scratch", dir, "").unwrap();
    assert!(unknown.filesystem.is_none() && !unknown.ok);
    // With safe options the verdict is the filesystem's own.
    assert_eq!(safe.ok, safe.persistent);
    f.op.close().await;
}

#[test]
fn the_sqlite_probe_needs_wal_full_sync_integrity_and_the_committed_row() {
    let ok = ["ok".to_owned()];
    assert!(sqlite_ok("wal", true, &ok, 1));
    assert!(!sqlite_ok("delete", true, &ok, 1));
    assert!(!sqlite_ok("wal", false, &ok, 1));
    assert!(!sqlite_ok("wal", true, &["row 1 missing".to_owned()], 1));
    assert!(!sqlite_ok("wal", true, &ok, 0));
}

fn authority(name: &str) -> (rcgen::CertificateParams, rcgen::KeyPair) {
    let mut p = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    p.distinguished_name
        .push(rcgen::DnType::CommonName, name.to_owned());
    (p, rcgen::KeyPair::generate().unwrap())
}
/// A leaf followed by `intermediates` certificates up to, but not including, the root.
/// Returns the root, the chain and the leaf's private key.
fn issued(intermediates: usize) -> (rcgen::Certificate, Vec<rcgen::Certificate>, rcgen::KeyPair) {
    let (params, key) = authority("root");
    let root = params.self_signed(&key).unwrap();
    let mut issuer = rcgen::Issuer::new(params, key);
    let mut chain = Vec::new();
    for i in 0..intermediates {
        let (params, key) = authority(&format!("intermediate {i}"));
        chain.insert(0, params.signed_by(&key, &issuer).unwrap());
        issuer = rcgen::Issuer::new(params, key);
    }
    let key = rcgen::KeyPair::generate().unwrap();
    let leaf = rcgen::CertificateParams::new(vec!["control.example.org".to_owned()])
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    chain.insert(0, leaf);
    (root, chain, key)
}

#[tokio::test]
async fn one_file_may_hold_every_intermediate_in_order() {
    let mut f = Fixture::new().await;
    let intermediate = f.config.certificate_chain[0].with_file_name("intermediate.der");
    f.config.certificate_chain.push(intermediate.clone());
    // Three intermediates, as in Let's Encrypt's default ECDSA chain.
    let (_, chain, key) = issued(3);
    write_private(&f.config.certificate_chain[0], chain[0].der());
    write_private(&f.config.tls_key, &key.serialize_der());
    let bundle: Vec<u8> = chain[1..].iter().flat_map(|c| c.der().to_vec()).collect();
    write_private(&intermediate, &bundle);
    let (read, _, host) = super::super::service::tls_files(&f.config).unwrap();
    assert_eq!(host, "control.example.org");
    assert_eq!(read.len(), 4);
    assert!(read.iter().zip(&chain).all(|(a, b)| a == b.der()));

    // Truncated, padded, empty and non-certificate content is refused, not ignored.
    let mut padded = bundle.clone();
    padded.push(0);
    for bad in [
        &bundle[..bundle.len() - 1],
        padded.as_slice(),
        b"",
        b"-----BEGIN CERTIFICATE-----",
    ] {
        std::fs::remove_file(&intermediate).unwrap();
        write_private(&intermediate, bad);
        assert_eq!(
            super::super::service::tls_files(&f.config).err(),
            Some(OperationError::InvalidConfiguration)
        );
    }
    // Eight certificates in total stay the limit, however they are divided over files.
    let (_, long, _) = issued(8);
    let bundle: Vec<u8> = long[1..].iter().flat_map(|c| c.der().to_vec()).collect();
    std::fs::remove_file(&intermediate).unwrap();
    write_private(&intermediate, &bundle);
    assert_eq!(
        super::super::service::tls_files(&f.config).err(),
        Some(OperationError::InvalidConfiguration)
    );
    f.op.close().await;
}

/// Runs the shipped certbot hook with its settings pointed at a temporary directory and
/// with stand-ins for `runuser`, `systemctl` and the controller's `check-tls`.
struct Hook {
    root: tempfile::TempDir,
}
impl Hook {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let p = root.path();
        for d in ["bin", "tls", "live"] {
            std::fs::create_dir(p.join(d)).unwrap();
        }
        let user = std::process::Command::new("id").arg("-un").output();
        let user = String::from_utf8(user.unwrap().stdout).unwrap();
        let mut script =
            include_str!("../../../../../../deploy/controller/renew-tls.sh").to_owned();
        for (setting, value) in [
            ("CONFIG=/etc/rolvya/deployment.json", "CONFIG=unused".into()),
            (
                "TLS_DIR=/etc/rolvya/tls",
                format!("TLS_DIR='{}'", p.join("tls").display()),
            ),
            (
                "SERVICE_USER=rolvya",
                format!("SERVICE_USER={}", user.trim()),
            ),
            (
                "BIN=/opt/rolvya/bin/rolvya-controller",
                format!("BIN='{}'", p.join("bin/check").display()),
            ),
        ] {
            assert_eq!(script.matches(&format!("\n{setting}\n")).count(), 1);
            script = script.replace(setting, &value);
        }
        std::fs::write(p.join("hook.sh"), script).unwrap();
        let restarts = p.join("restarts");
        let hook = Self { root };
        hook.tool("runuser", "shift 3; exec \"$@\"");
        hook.tool(
            "systemctl",
            &format!("echo \"$@\" >> '{}'", restarts.display()),
        );
        hook.verdict(true);
        hook
    }
    fn tool(&self, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let path = self.root.path().join("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn verdict(&self, accepted: bool) {
        self.tool("check", if accepted { "exit 0" } else { "exit 1" });
    }
    fn renew(&self, chain: &[rcgen::Certificate], key: &rcgen::KeyPair) -> bool {
        let live = self.root.path().join("live");
        let pem: String = chain.iter().map(|c| c.pem()).collect();
        std::fs::write(live.join("fullchain.pem"), pem).unwrap();
        std::fs::write(live.join("privkey.pem"), key.serialize_pem()).unwrap();
        let path = format!(
            "{}:{}",
            self.root.path().join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        std::process::Command::new("sh")
            .arg(self.root.path().join("hook.sh"))
            .env("PATH", path)
            .env("RENEWED_LINEAGE", live)
            .status()
            .unwrap()
            .success()
    }
    fn installed(&self) -> std::collections::BTreeMap<String, Vec<u8>> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::read_dir(self.root.path().join("tls"))
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                assert_eq!(e.metadata().unwrap().permissions().mode() & 0o777, 0o600);
                let name = e.file_name().into_string().unwrap();
                (name, std::fs::read(e.path()).unwrap())
            })
            .collect()
    }
    fn restarts(&self) -> usize {
        std::fs::read_to_string(self.root.path().join("restarts"))
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }
}

#[test]
fn renewal_hook_installs_any_public_chain_length_and_restores_on_refusal() {
    let hook = Hook::new();
    let expected = |chain: &[rcgen::Certificate], key: &rcgen::KeyPair| {
        std::collections::BTreeMap::from([
            ("leaf.der".to_owned(), chain[0].der().to_vec()),
            (
                "intermediate.der".to_owned(),
                chain[1..].iter().flat_map(|c| c.der().to_vec()).collect(),
            ),
            ("private.der".to_owned(), key.serialize_der()),
        ])
    };
    // A refused first installation leaves nothing behind.
    let (_, first, first_key) = issued(3);
    hook.verdict(false);
    assert!(!hook.renew(&first, &first_key));
    assert!(hook.installed().is_empty());
    // An accepted first installation starts nothing: the controller may not be set up yet.
    hook.verdict(true);
    assert!(hook.renew(&first, &first_key));
    assert!(hook.installed() == expected(&first, &first_key));
    assert_eq!(hook.restarts(), 0);
    // A renewal may change the chain length, and restarts the service once.
    let (_, second, second_key) = issued(1);
    assert!(hook.renew(&second, &second_key));
    assert!(hook.installed() == expected(&second, &second_key));
    assert_eq!(hook.restarts(), 1);
    // A refused renewal restores the previous files and does not restart.
    hook.verdict(false);
    assert!(!hook.renew(&first, &first_key));
    assert!(hook.installed() == expected(&second, &second_key));
    // A lone leaf and an oversized chain are refused before anything is replaced.
    hook.verdict(true);
    for intermediates in [0, 8] {
        let (_, chain, key) = issued(intermediates);
        assert!(!hook.renew(&chain, &key));
        assert!(hook.installed() == expected(&second, &second_key));
    }
    assert_eq!(hook.restarts(), 1);
}

#[tokio::test]
async fn a_private_certificate_passes_only_behind_a_configured_proxy() {
    let mut f = Fixture::new().await;
    let tls = f.root.path().join("config");
    let key = rcgen::KeyPair::generate().unwrap();
    let mut own = rcgen::CertificateParams::new(vec!["control.example.org".to_owned()]).unwrap();
    own.not_before = rcgen::date_time_ymd(2026, 1, 1);
    own.not_after = rcgen::date_time_ymd(2031, 1, 1);
    let own = own.self_signed(&key).unwrap();
    f.config.certificate_chain = vec![tls.join("own.der")];
    f.config.tls_key = tls.join("own-key.der");
    write_private(&f.config.certificate_chain[0], own.der());
    write_private(&f.config.tls_key, &key.serialize_der());
    assert_eq!(
        HostOperator::check_tls(&f.config).err(),
        Some(OperationError::Unauthorized)
    );
    f.config.reverse_proxy = Some(ReverseProxy {
        trusted_addresses: vec!["10.66.0.1".parse().unwrap()],
    });
    let check = HostOperator::check_tls(&f.config).unwrap();
    assert_eq!(check.chain_certificates, 1);
    // The worker listener has its own certificate, and `check-tls` covers it too.
    assert!(check.worker_listener.is_none());
    f.config.worker_listener = Some(WorkerListenerConfig {
        listen: "0.0.0.0:8444".parse().unwrap(),
        origin: "https://control.example.org:8444".into(),
        certificate: f.config.certificate_chain[0].clone(),
        tls_key: f.config.tls_key.clone(),
        allowed_networks: vec!["10.20.0.0/24".to_owned().try_into().unwrap()],
    });
    let both = HostOperator::check_tls(&f.config).unwrap();
    assert_eq!(both.worker_listener.unwrap().valid_until, both.valid_until);
    f.config.worker_listener.as_mut().unwrap().origin = "https://other.example.org:8444".into();
    assert_eq!(
        HostOperator::check_tls(&f.config).err(),
        Some(OperationError::Unauthorized)
    );
    f.config.worker_listener = None;
    f.config.canonical_origin = "https://other.example.org".into();
    assert_eq!(
        HostOperator::check_tls(&f.config).err(),
        Some(OperationError::Unauthorized)
    );
    f.op.close().await;
}
