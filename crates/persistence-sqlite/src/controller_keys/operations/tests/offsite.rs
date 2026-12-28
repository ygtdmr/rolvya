//! ADR 0055: copies in an S3-compatible bucket. The bucket here is an in-process fixture;
//! it proves this client's behavior, not any provider's.
use super::*;
use crate::controller_keys::operations::offsite::Bucket;
use axum::{
    body::Body,
    extract::{Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use std::collections::{BTreeMap, btree_map::Entry};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Remote {
    objects: BTreeMap<String, Vec<u8>>,
    /// Answers that replace the real one, after its effect.
    answers: Vec<StatusCode>,
    page: usize,
    /// Cloudflare R2 checks a retention lock before `If-None-Match` and answers 409.
    locked: bool,
    requests: Vec<String>,
}
type Shared = Arc<Mutex<Remote>>;
async fn remote(State(remote): State<Shared>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let header = |name: &str| parts.headers.get(name).unwrap().to_str().unwrap();
    assert!(header("authorization").starts_with("AWS4-HMAC-SHA256 Credential=fixture-id/"));
    assert_eq!(
        header("x-amz-content-sha256"),
        hex(&Sha256::digest(&bytes)),
        "the signed digest covers the body"
    );
    let mut remote = remote.lock().unwrap();
    let locked = remote.locked;
    let path = parts.uri.path().strip_prefix("/fixture-bucket").unwrap();
    let key = path.trim_start_matches('/').to_owned();
    remote.requests.push(format!("{} {key}", parts.method));
    let answer = match parts.method {
        Method::PUT => {
            assert_eq!(header("if-none-match"), "*");
            assert_eq!(header("content-length"), bytes.len().to_string());
            match remote.objects.entry(key) {
                Entry::Occupied(_) if locked => StatusCode::CONFLICT.into_response(),
                Entry::Occupied(_) => StatusCode::PRECONDITION_FAILED.into_response(),
                Entry::Vacant(entry) => {
                    entry.insert(bytes.to_vec());
                    StatusCode::OK.into_response()
                }
            }
        }
        Method::GET if key.is_empty() => {
            let query: BTreeMap<String, String> =
                url::form_urlencoded::parse(parts.uri.query().unwrap().as_bytes())
                    .into_owned()
                    .collect();
            assert_eq!(query["list-type"], "2");
            let after = query.get("start-after").cloned().unwrap_or_default();
            let keys: Vec<&String> = remote
                .objects
                .keys()
                .filter(|k| k.starts_with(&query["prefix"]) && **k > after)
                .collect();
            let shown = keys.len().min(remote.page);
            let mut xml = format!(
                "<?xml version=\"1.0\"?><ListBucketResult><IsTruncated>{}</IsTruncated>",
                shown < keys.len()
            );
            for key in &keys[..shown] {
                xml += &format!("<Contents><Key>{key}</Key></Contents>");
            }
            (xml + "</ListBucketResult>").into_response()
        }
        Method::GET => match remote.objects.get(&key) {
            Some(bytes) => Body::from(bytes.clone()).into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        },
        _ => panic!("the client never sends {}", parts.method),
    };
    if remote.answers.is_empty() {
        answer
    } else {
        remote.answers.remove(0).into_response()
    }
}
struct Offsite {
    remote: Shared,
    config: OffsiteConfig,
}
impl Offsite {
    async fn new(f: &Fixture) -> Self {
        let remote = Shared::new(Mutex::new(Remote {
            page: 1000,
            ..Default::default()
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let app = axum::Router::new()
            .fallback(self::remote)
            .layer(axum::extract::DefaultBodyLimit::disable())
            .with_state(remote.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let credential_file = f.root.path().join("config/offsite.json");
        write_private(
            &credential_file,
            br#"{"access_key_id":"fixture-id","secret_access_key":"fixture-secret"}"#,
        );
        Self {
            remote,
            config: OffsiteConfig {
                endpoint,
                region: "auto".into(),
                bucket: "fixture-bucket".into(),
                credential_file,
                keep_local: true,
            },
        }
    }
    fn bucket(&self) -> Bucket {
        Bucket::fixture(&self.config)
    }
    async fn copy(&self, f: &Fixture) -> Result<Vec<OffsiteReceipt>, OperationError> {
        f.op.copy_offsite_with(&self.config, || Ok(self.bucket()))
            .await
    }
    fn answer(&self, answers: &[StatusCode]) {
        self.remote.lock().unwrap().answers = answers.to_vec();
    }
    fn keys(&self) -> Vec<String> {
        self.remote
            .lock()
            .unwrap()
            .objects
            .keys()
            .cloned()
            .collect()
    }
}
async fn initialized() -> (Fixture, Offsite) {
    let mut f = Fixture::new().await;
    f.initialize().await;
    let offsite = Offsite::new(&f).await;
    f.config.offsite_backup = Some(offsite.config.clone());
    f.op.config.offsite_backup = Some(offsite.config.clone());
    (f, offsite)
}
async fn copies(f: &Fixture) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM controller_backup_copies")
        .fetch_one(&f.op.store.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_newest_points_are_copied_once_and_restore_on_a_new_host() {
    let (f, offsite) = initialized().await;
    assert_eq!(f.op.offsite_state().await.unwrap(), "never");
    assert!(offsite.copy(&f).await.unwrap().is_empty());
    let skipped = f.op.backup(BackupClass::Frequent).await.unwrap();
    // Recorded in the same second, the newer of two points would be decided by its name.
    aged(&f, 60).await;
    let frequent = f.op.backup(BackupClass::Frequent).await.unwrap();
    let daily = f.op.backup(BackupClass::Daily).await.unwrap();
    let receipts = offsite.copy(&f).await.unwrap();
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0].id, frequent.id);
    assert_eq!(receipts[0].envelope_sha256, frequent.envelope_sha256);
    assert_eq!(receipts[1].id, daily.id);
    assert_eq!(f.op.offsite_state().await.unwrap(), "recent");
    assert_eq!(f.op.readiness().await.unwrap().offsite_backup, "recent");
    let keys = offsite.keys();
    assert!(keys[0].starts_with("daily/") && keys[0].ends_with(".rvbackup"));
    assert!(keys[1].starts_with("frequent/"));
    assert!(!keys.iter().any(|k| k.contains(&skipped.id)));

    // Nothing due: no request at all, and the copy itself is no reason for a new backup.
    let requests = offsite.remote.lock().unwrap().requests.len();
    assert!(offsite.copy(&f).await.unwrap().is_empty());
    assert_eq!(offsite.remote.lock().unwrap().requests.len(), requests);
    assert!(f.op.unchanged_since_backup().await.unwrap());

    // The new host has the configuration, backup key and bucket credentials, no database.
    let (root, target) = f.restored_config().await;
    let source = root.path().join("fetched");
    std::fs::create_dir(&source).unwrap();
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o700)).unwrap();
    let point = HostOperator::fetch_offsite_with(&target, &offsite.bucket(), &daily.id, &source)
        .await
        .unwrap();
    assert_eq!(point.class, "daily");
    let receipt = HostOperator::restore_database(
        &target,
        &FilesystemDestination::open(&source).unwrap(),
        &daily.id,
    )
    .await
    .unwrap();
    assert_eq!(receipt.backup_id, daily.id);
    f.op.close().await;
}
/// Moves every recorded point into the past.
async fn aged(f: &Fixture, seconds: i64) {
    let mut c = f.op.store.pool.acquire().await.unwrap();
    let trigger: String =
        sqlx::query_scalar("SELECT sql FROM sqlite_schema WHERE name='controller_backup_update'")
            .fetch_one(&mut *c)
            .await
            .unwrap();
    for sql in [
        "DROP TRIGGER controller_backup_update".to_owned(),
        format!("UPDATE controller_backup_points SET recorded_at=recorded_at-{seconds}"),
        trigger,
    ] {
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
            .execute(&mut *c)
            .await
            .unwrap();
    }
}
#[tokio::test]
async fn a_failed_or_altered_copy_is_never_recorded() {
    let (f, offsite) = initialized().await;
    f.op.backup(BackupClass::Frequent).await.unwrap();
    // The object is stored, but the answer is lost or refused. The next attempt finds it.
    for (status, error) in [
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            OperationError::Unavailable,
        ),
        (StatusCode::FORBIDDEN, OperationError::Unauthorized),
        // A redirect is not followed.
        (StatusCode::TEMPORARY_REDIRECT, OperationError::Unavailable),
    ] {
        offsite.answer(&[status]);
        assert_eq!(offsite.copy(&f).await.unwrap_err(), error);
        assert_eq!(copies(&f).await, 0);
    }
    // Other content under this name is reported and stays as it is.
    let key = offsite.keys().remove(0);
    let stored = offsite.remote.lock().unwrap().objects[&key].clone();
    for altered in [
        stored[..stored.len() - 1].to_vec(),
        [&stored[..], b"x"].concat(),
        {
            let mut bytes = stored.clone();
            bytes[100] ^= 1;
            bytes
        },
    ] {
        offsite
            .remote
            .lock()
            .unwrap()
            .objects
            .insert(key.clone(), altered.clone());
        assert_eq!(
            offsite.copy(&f).await.unwrap_err(),
            OperationError::Integrity
        );
        assert_eq!(copies(&f).await, 0);
        assert_eq!(offsite.remote.lock().unwrap().objects[&key], altered);
    }
    // A conflict without a stored object is a failure, not a copy.
    offsite.remote.lock().unwrap().objects.clear();
    offsite.answer(&[StatusCode::CONFLICT, StatusCode::NOT_FOUND]);
    assert_eq!(
        offsite.copy(&f).await.unwrap_err(),
        OperationError::Unavailable
    );
    assert_eq!(copies(&f).await, 0);
    offsite.remote.lock().unwrap().locked = true;
    offsite.remote.lock().unwrap().objects.insert(key, stored);
    assert_eq!(offsite.copy(&f).await.unwrap().len(), 1);
    assert_eq!(copies(&f).await, 1);

    // A point that stays uncopied for longer than one interval is reported.
    f.op.backup(BackupClass::Daily).await.unwrap();
    assert_eq!(f.op.offsite_state().await.unwrap(), "recent");
    aged(&f, 901).await;
    assert_eq!(f.op.offsite_state().await.unwrap(), "stale");
    f.op.close().await;
}
#[tokio::test]
async fn without_local_copies_a_point_leaves_this_host_only_after_its_copy() {
    let (mut f, offsite) = initialized().await;
    let files = |f: &Fixture| {
        std::fs::read_dir(&f.config.backup_destination)
            .unwrap()
            .filter(|e| {
                let name = e.as_ref().unwrap().file_name();
                name.to_str().unwrap().ends_with(".rvbackup")
            })
            .count()
    };
    f.op.backup(BackupClass::Frequent).await.unwrap();
    f.op.backup(BackupClass::Daily).await.unwrap();
    offsite.copy(&f).await.unwrap();
    // Local copies are kept unless the administrator says otherwise.
    assert_eq!(f.op.retain_backups().await.unwrap(), 0);
    assert_eq!(files(&f), 2);

    f.op.config.offsite_backup.as_mut().unwrap().keep_local = false;
    aged(&f, 60).await;
    let waiting = f.op.backup(BackupClass::Frequent).await.unwrap();
    assert_eq!(f.op.retain_backups().await.unwrap(), 2);
    // The service is unreachable: the point without a copy stays here.
    offsite.answer(&[StatusCode::SERVICE_UNAVAILABLE]);
    assert!(offsite.copy(&f).await.is_err());
    assert_eq!(f.op.retain_backups().await.unwrap(), 0);
    assert_eq!(files(&f), 1);
    assert_eq!(offsite.copy(&f).await.unwrap()[0].id, waiting.id);
    assert_eq!(f.op.retain_backups().await.unwrap(), 1);
    assert_eq!(files(&f), 0);
    assert_eq!(f.op.retain_backups().await.unwrap(), 0);

    // The recorded copy counts as the current backup and as the base of the comparison.
    assert!(f.op.backup_current().await.unwrap());
    assert!(f.op.unchanged_since_backup().await.unwrap());
    assert_eq!(f.op.offsite_state().await.unwrap(), "recent");
    assert!(offsite.copy(&f).await.unwrap().is_empty());
    // Local copies again: the missing one no longer counts, so the next backup is due.
    f.op.config.offsite_backup.as_mut().unwrap().keep_local = true;
    assert!(!f.op.backup_current().await.unwrap());
    assert!(!f.op.unchanged_since_backup().await.unwrap());
    f.op.close().await;
}
#[tokio::test]
async fn a_damaged_local_point_is_not_copied() {
    let (f, offsite) = initialized().await;
    let point = f.op.backup(BackupClass::Frequent).await.unwrap();
    let path = f
        .config
        .backup_destination
        .join(format!("{}.rvbackup", point.id));
    let mut bytes = std::fs::read(&path).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    std::fs::write(&path, bytes).unwrap();
    assert!(offsite.copy(&f).await.is_err());
    assert!(offsite.remote.lock().unwrap().requests.is_empty());
    f.op.close().await;
}
#[tokio::test]
async fn a_listing_spans_pages_and_a_fetched_copy_must_authenticate() {
    let (f, offsite) = initialized().await;
    let mut ids = Vec::new();
    for _ in 0..3 {
        aged(&f, 60).await;
        ids.push(f.op.backup(BackupClass::Frequent).await.unwrap().id);
        offsite.copy(&f).await.unwrap();
    }
    offsite.remote.lock().unwrap().page = 1;
    // Names that this controller does not write.
    for foreign in ["frequent/zz", "frequent/1-2.rvbackup", "daily/notes.txt"] {
        offsite
            .remote
            .lock()
            .unwrap()
            .objects
            .insert(foreign.into(), vec![1]);
    }
    let mut listed: Vec<String> = offsite
        .bucket()
        .listed()
        .await
        .into_iter()
        .map(|p| p.id)
        .collect();
    listed.sort();
    let mut expected = ids.clone();
    expected.sort();
    assert_eq!(listed, expected);

    let directory = f.root.path().join("fetched");
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let bucket = offsite.bucket();
    let fetch = |id: String| {
        let (config, bucket, directory) = (&f.config, &bucket, &directory);
        async move { HostOperator::fetch_offsite_with(config, bucket, &id, directory).await }
    };
    assert_eq!(
        fetch("0".repeat(64)).await.unwrap_err(),
        OperationError::InvalidConfiguration
    );
    let key = offsite
        .keys()
        .into_iter()
        .find(|k| k.contains(&ids[0]))
        .unwrap();
    let stored = offsite.remote.lock().unwrap().objects[&key].clone();
    // Another authentic backup under this name, a truncated one, and an altered one.
    let other = offsite
        .keys()
        .into_iter()
        .find(|k| k.contains(&ids[1]))
        .unwrap();
    let other = offsite.remote.lock().unwrap().objects[&other].clone();
    for wrong in [other, stored[..stored.len() - 1].to_vec(), vec![0; 5000]] {
        offsite
            .remote
            .lock()
            .unwrap()
            .objects
            .insert(key.clone(), wrong);
        assert_eq!(
            fetch(ids[0].clone()).await.unwrap_err(),
            OperationError::Integrity
        );
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    }
    offsite.remote.lock().unwrap().objects.insert(key, stored);
    fetch(ids[0].clone()).await.unwrap();
    f.op.close().await;
}
#[test]
fn the_bucket_is_named_exactly_and_only_over_https() {
    let with = |field: &str, value: &str| {
        let mut c = serde_json::to_value(config()).unwrap();
        c["offsite_backup"] = serde_json::json!({
            "endpoint":"https://account.storage.example","region":"auto",
            "bucket":"rolvya-backups","credential_file":"/etc/rolvya/offsite.json"
        });
        if !field.is_empty() {
            c["offsite_backup"][field] = value.into();
        }
        serde_json::from_value::<DeploymentConfig>(c).is_ok_and(|c| c.validate().is_ok())
    };
    assert!(config().offsite_backup.is_none());
    let kept: OffsiteConfig = serde_json::from_value(serde_json::json!({
        "endpoint":"https://account.storage.example","region":"auto",
        "bucket":"rolvya-backups","credential_file":"/etc/rolvya/offsite.json"
    }))
    .unwrap();
    assert!(kept.keep_local);
    assert!(with("", ""));
    assert!(with("endpoint", "https://storage.example:9000"));
    for (field, wrong) in [
        ("endpoint", "http://account.storage.example"),
        ("endpoint", "https://account.storage.example/"),
        ("endpoint", "https://account.storage.example/bucket"),
        ("endpoint", "https://user@account.storage.example"),
        ("endpoint", "account.storage.example"),
        ("region", ""),
        ("region", "eu west"),
        ("bucket", "ab"),
        ("bucket", "Upper"),
        ("bucket", "../other"),
        ("bucket", "-edge"),
        ("credential_file", "offsite.json"),
        ("credential_file", "/srv/rolvya-backups/offsite.json"),
        ("prefix", "unknown-field"),
    ] {
        assert!(!with(field, wrong), "{field}={wrong}");
    }
}
/// The same client against a real S3-compatible server on loopback, which the fixture cannot
/// replace: it checks the signature. Run it with an existing empty bucket `fixture-bucket`
/// and the credentials `fixture-id` and `fixture-secret`.
#[tokio::test]
#[ignore = "needs a local S3-compatible server in ROLVYA_S3_TEST_ENDPOINT"]
async fn a_real_local_server_accepts_copies_and_refuses_replacement() {
    let (f, mut offsite) = initialized().await;
    offsite.config.endpoint = std::env::var("ROLVYA_S3_TEST_ENDPOINT").unwrap();
    let point = f.op.backup(BackupClass::Frequent).await.unwrap();
    assert_eq!(offsite.copy(&f).await.unwrap()[0].id, point.id);
    // Without the record, the stored object is found, read back and recorded again.
    sqlx::raw_sql(
        "DROP TRIGGER controller_backup_copy_delete; DELETE FROM controller_backup_copies",
    )
    .execute(&f.op.store.pool)
    .await
    .unwrap();
    assert_eq!(offsite.copy(&f).await.unwrap()[0].id, point.id);
    assert_eq!(offsite.bucket().listed().await[0].id, point.id);
    let directory = f.root.path().join("fetched");
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    HostOperator::fetch_offsite_with(&f.config, &offsite.bucket(), &point.id, &directory)
        .await
        .unwrap();
    std::fs::remove_file(&offsite.config.credential_file).unwrap();
    write_private(
        &offsite.config.credential_file,
        br#"{"access_key_id":"fixture-id","secret_access_key":"wrong-secret"}"#,
    );
    f.op.backup(BackupClass::Daily).await.unwrap();
    assert_eq!(
        offsite.copy(&f).await.unwrap_err(),
        OperationError::Unauthorized
    );
    f.op.close().await;
}
