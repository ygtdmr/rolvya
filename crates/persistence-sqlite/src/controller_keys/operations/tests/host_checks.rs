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
