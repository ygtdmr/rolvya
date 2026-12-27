//! Chunked backup envelopes: format, tampering, compatibility and memory use.
use super::super::envelope::{BACKUP_DOMAIN_V1, CHUNK, Sealed, open};
use super::*;
use std::io::{Read, Write};

const HEADER: usize = 28;
const FRAME: usize = CHUNK + 16;

fn key() -> backup::BackupKey {
    backup::BackupKey::from_bytes(&[0x42; 32]).unwrap()
}
fn manifest(db: &[u8]) -> Vec<u8> {
    canonical(&BackupManifest {
        version: 1,
        id: "ab".repeat(32),
        installation: "installation".into(),
        key_id: "key".into(),
        key_version: 1,
        schema: 1,
        created_at: 1,
        class: BackupClass::Daily,
        database_bytes: db.len() as u64,
        database_sha256: hex(&Sha256::digest(db)),
        tables: Vec::new(),
        external_artifact_bytes_included: false,
    })
    .unwrap()
}
/// `length` plaintext bytes in total, manifest included.
fn database(length: usize) -> Vec<u8> {
    let mut db: Vec<u8> = (0..length).map(|i| (i / 7) as u8).collect();
    while 4 + manifest(&db).len() + db.len() > length {
        db.pop();
    }
    db
}
fn seal(db: &[u8]) -> Vec<u8> {
    let mut sealed = Sealed::new(&key(), &manifest(db), db, db.len() as u64).unwrap();
    let mut bytes = Vec::new();
    sealed.read_to_end(&mut bytes).unwrap();
    assert_eq!(sealed.digest().unwrap(), hex(&Sha256::digest(&bytes)));
    bytes
}
fn refused(bytes: &[u8]) -> bool {
    open(&key(), bytes, &mut std::io::sink()).is_err()
}

#[test]
fn every_length_around_a_chunk_boundary_round_trips() {
    for total in [2000, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 1] {
        let db = database(total);
        let bytes = seal(&db);
        let mut out = Vec::new();
        let opened = open(&key(), &bytes[..], &mut out).unwrap();
        assert!(out == db, "{total}");
        assert_eq!(opened.digest, hex(&Sha256::digest(&bytes)));
        assert!(!bytes.windows(12).any(|w| w == b"installation"));
        let plain = 4 + manifest(&db).len() + db.len();
        assert_eq!(bytes.len(), HEADER + plain + plain.div_ceil(CHUNK) * 16);
    }
    // The same content never gives the same envelope.
    let db = database(2000);
    assert_ne!(seal(&db), seal(&db));
}
#[test]
fn reordered_repeated_missing_foreign_or_changed_chunks_are_refused() {
    let db = database(4 * CHUNK + 100);
    let bytes = seal(&db);
    let (header, body) = bytes.split_at(HEADER);
    let frames: Vec<&[u8]> = body.chunks(FRAME).collect();
    assert_eq!(frames.len(), 5);
    let join = |order: &[usize]| {
        let mut all = header.to_vec();
        order.iter().for_each(|i| all.extend(frames[*i]));
        all
    };
    assert!(!refused(&join(&[0, 1, 2, 3, 4])));
    for order in [
        &[0, 2, 1, 3, 4][..],
        &[0, 1, 1, 2, 3, 4],
        &[0, 1, 3, 4],
        &[1, 2, 3, 4],
        &[0, 1, 2, 3],
        &[0, 1, 2, 3, 4, 4],
        &[0],
        &[4],
        &[],
    ] {
        assert!(refused(&join(order)), "{order:?}");
    }
    // Truncation inside a chunk, inside the header and trailing data.
    for length in [0, 8, 9, HEADER - 1, HEADER, HEADER + 5, bytes.len() - 1] {
        assert!(refused(&bytes[..length]), "{length}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(refused(&longer));
    // A chunk at the same position of another envelope under the same key.
    let other = seal(&db);
    let mut mixed = bytes.clone();
    mixed[HEADER + FRAME..HEADER + 2 * FRAME]
        .copy_from_slice(&other[HEADER + FRAME..HEADER + 2 * FRAME]);
    assert!(refused(&mixed));
    // One flipped bit in the version, the prefix, any chunk or any tag.
    for at in [
        8,
        9,
        HEADER - 1,
        HEADER,
        HEADER + FRAME - 1,
        HEADER + 3 * FRAME,
        bytes.len() - 1,
    ] {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        assert!(refused(&changed), "{at}");
    }
    let wrong = backup::BackupKey::from_bytes(&[0x43; 32]).unwrap();
    assert!(open(&wrong, &bytes[..], &mut std::io::sink()).is_err());
}
#[test]
fn a_version_one_envelope_stays_readable_and_a_false_manifest_is_refused() {
    let db = database(CHUNK + 100);
    let v1 = |manifest: &[u8], db: &[u8]| {
        let mut plain = (manifest.len() as u32).to_be_bytes().to_vec();
        plain.extend(manifest);
        plain.extend(db);
        backup::seal(&key(), BACKUP_DOMAIN_V1, &plain).unwrap()
    };
    let bytes = v1(&manifest(&db), &db);
    let mut out = Vec::new();
    let opened = open(&key(), &bytes[..], &mut out).unwrap();
    assert!(out == db);
    assert_eq!(opened.digest, hex(&Sha256::digest(&bytes)));
    assert!(refused(&bytes[..bytes.len() - 1]));
    // Authenticated, but the manifest describes another database.
    assert!(refused(&v1(&manifest(b"other"), &db)));
    let mut false_v2 = Vec::new();
    Sealed::new(&key(), &manifest(b"other"), &db[..], db.len() as u64)
        .unwrap()
        .read_to_end(&mut false_v2)
        .unwrap();
    assert!(refused(&false_v2));
}
#[test]
fn a_database_shorter_than_declared_is_never_sealed_completely() {
    let db = database(2 * CHUNK);
    let mut sealed = Sealed::new(&key(), &manifest(&db), &db[1..], db.len() as u64).unwrap();
    assert!(sealed.read_to_end(&mut Vec::new()).is_err());
    assert!(sealed.digest().is_err());
}
#[tokio::test]
async fn a_failed_publication_leaves_nothing_behind() {
    let f = Fixture::new().await;
    let d = files::PrivateDirectory::open(&f.config.backup_destination).unwrap();
    let failed = d.publish_with("point", |file| {
        file.write_all(b"partial").unwrap();
        Err::<(), _>(OperationError::Integrity)
    });
    assert_eq!(failed, Err(OperationError::Integrity));
    assert_eq!(std::fs::read_dir(&d.path).unwrap().count(), 0);
    d.publish("point", b"complete").unwrap();
    assert_eq!(&*d.read("point", 100).unwrap(), b"complete");
    f.op.close().await;
}

/// Highest resident memory in KiB since the last [`reset_peak`].
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
    line.unwrap()
        .trim()
        .trim_end_matches(" kB")
        .parse()
        .unwrap()
}
fn reset_peak() {
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
}
/// Runs alone in its own process, because the peak belongs to the whole process.
#[tokio::test]
async fn backup_memory_child() {
    // Database size in MiB. The limit is the same for every size; run this test alone with
    // 240 in a release build to measure the largest supported database.
    let Ok(size) = std::env::var("ROLVYA_OPS_MEMORY_CHILD") else {
        return;
    };
    let size: i64 = size.parse().unwrap();
    const LIMIT_KIB: u64 = 96 * 1024;
    let f = Fixture::new().await;
    f.initialize().await;
    // Any table will do: snapshot and inventory cover all of them.
    sqlx::raw_sql("CREATE TABLE ballast(id INTEGER PRIMARY KEY, content BLOB NOT NULL)")
        .execute(&f.op.store.pool)
        .await
        .unwrap();
    sqlx::query("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<?) INSERT INTO ballast SELECT i,randomblob(1048000) FROM n")
        .bind(size)
        .execute(&f.op.store.pool)
        .await
        .unwrap();
    let measure = |step: &str, started: std::time::Instant| {
        let peak = peak();
        println!("{step}: {peak} KiB, {} ms", started.elapsed().as_millis());
        assert!(peak < LIMIT_KIB, "{step} used {peak} KiB");
        reset_peak();
    };
    reset_peak();
    let started = std::time::Instant::now();
    let point = f.op.backup(BackupClass::Frequent).await.unwrap();
    measure("backup", started);
    let (_target, target) = f.restored_config().await;
    let source = FilesystemDestination::open(&f.config.backup_destination).unwrap();
    let started = std::time::Instant::now();
    HostOperator::restore_database(&target, &source, &point.id)
        .await
        .unwrap();
    measure("restore", started);
    assert!(std::fs::metadata(&target.database).unwrap().len() > size as u64 * 1_000_000);
    f.op.close().await;
}
#[test]
fn memory_for_backup_and_restore_does_not_grow_with_the_database() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "controller_keys::operations::tests::envelopes::backup_memory_child",
            "--nocapture",
        ])
        .env("ROLVYA_OPS_MEMORY_CHILD", "32")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    print!("{text}");
    assert!(
        output.status.success() && text.contains("restore: "),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
#[tokio::test]
async fn retention_reads_a_point_only_when_a_deletion_depends_on_it() {
    let f = Fixture::new().await;
    f.initialize().await;
    let damage = |id: &str| {
        let path = f.config.backup_destination.join(format!("{id}.rvbackup"));
        let mut bytes = std::fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&path, bytes).unwrap();
    };
    let point = f.op.backup(BackupClass::Frequent).await.unwrap();
    damage(&point.id);
    assert_eq!(f.op.retain_backups().await, Ok(0));
    // An expired daily point is kept while its replacement is damaged.
    let (old, new) = archived_point(&f, BackupClass::Daily, 31).await;
    damage(&new);
    assert_eq!(f.op.retain_backups().await, Err(OperationError::Integrity));
    let old = f.config.backup_destination.join(format!("{old}.rvbackup"));
    assert!(old.exists());
    f.op.close().await;
}
