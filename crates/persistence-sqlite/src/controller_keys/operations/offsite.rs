//! ADR 0055: copies of verified recovery points in an S3-compatible bucket outside this host.
//!
//! The local point stays the recorded backup. This module only copies its encrypted envelope,
//! reads the stored object back and records the copy. It never deletes or overwrites an
//! object: the bucket's lifecycle rules expire copies, so these credentials need no deletion
//! and a compromised controller has no code path that removes history.
use super::backup::{BackupKey, newest_unretired, recorded_point, verified};
use super::envelope::MAX_ENVELOPE;
use super::files::PrivateDirectory;
use super::*;
use aws_sigv4::http_request::{
    PayloadChecksumKind, PercentEncodingMode, SignableBody, SignableRequest, SigningSettings,
    UriPathNormalizationMode, sign,
};
use aws_sigv4::sign::v4;
use reqwest::{Method, Response, StatusCode, header};
use std::io::{self, Read};
use std::time::{Duration, SystemTime};

/// SHA-256 of an empty body.
const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const SUFFIX: &str = ".rvbackup";
const MAX_LISTING: usize = 2 * 1024 * 1024;
/// 1000 objects each. Lifecycle rules keep a bucket far below this.
const MAX_PAGES: usize = 16;
/// The largest envelope on a slow uplink. A stalled transfer ends much earlier.
const TRANSFER: Duration = Duration::from_secs(1800);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OffsiteConfig {
    /// HTTPS origin of the service, without a path. Requests use path-style addresses.
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    /// Private JSON file with `access_key_id` and `secret_access_key`.
    pub credential_file: PathBuf,
    /// Whether this host also keeps its backups. Off: a backup is still written here first,
    /// and removed once its copy is verified and recorded.
    #[serde(default = "kept")]
    pub keep_local: bool,
}
fn kept() -> bool {
    true
}
impl OffsiteConfig {
    pub(super) fn validate(&self) -> Result<(), OperationError> {
        let invalid = OperationError::InvalidConfiguration;
        let origin = url::Url::parse(&self.endpoint).map_err(|_| invalid)?;
        let label = |s: &str, max: usize| {
            (1..=max).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        // Tests use a loopback fixture. `Bucket::open` stays HTTPS-only in every build.
        let fixture = cfg!(test) && self.endpoint.starts_with("http://127.0.0.1:");
        if (origin.scheme() != "https" && !fixture)
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.origin().ascii_serialization() != self.endpoint
            || !label(&self.region, 32)
            || !label(&self.bucket, 63)
            || self.bucket.len() < 3
            || self.bucket.starts_with('-')
            || self.bucket.ends_with('-')
            || !config::normalized(&self.credential_file)
        {
            return Err(invalid);
        }
        Ok(())
    }
    fn identity(&self) -> String {
        hex(&Sha256::digest(
            format!("s3\0{}\0{}", self.endpoint, self.bucket).as_bytes(),
        ))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    access_key_id: String,
    secret_access_key: String,
}
impl Drop for Credentials {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.secret_access_key.zeroize();
    }
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OffsitePoint {
    pub id: String,
    pub class: &'static str,
    pub created_at: i64,
}
impl OffsitePoint {
    /// Names sort by time inside a class. Each class is one prefix, so that one lifecycle
    /// rule per prefix can express its retention.
    fn key(&self) -> String {
        format!("{}/{:010}-{}{SUFFIX}", self.class, self.created_at, self.id)
    }
    fn parse(key: &str) -> Option<Self> {
        let (class, name) = key.split_once('/')?;
        let (time, id) = name.strip_suffix(SUFFIX)?.split_once('-')?;
        let point = Self {
            id: id.to_owned(),
            class: [BackupClass::Frequent, BackupClass::Daily]
                .map(BackupClass::name)
                .into_iter()
                .find(|c| *c == class)?,
            created_at: time.parse().ok()?,
        };
        (config::digest(id) && point.key() == key).then_some(point)
    }
}
#[derive(Debug, Serialize)]
pub struct OffsiteReceipt {
    pub id: String,
    pub class: &'static str,
    pub envelope_sha256: String,
    pub destination: String,
}
pub(super) struct Bucket {
    client: reqwest::Client,
    config: OffsiteConfig,
    credentials: Credentials,
}
impl Bucket {
    fn open(config: &OffsiteConfig) -> Result<Self, OperationError> {
        config.validate()?;
        let tls = crate::controller_keys::worker_auth::https::tls::client()
            .map_err(|_| OperationError::Unavailable)?;
        let client = Self::client()
            .tls_backend_preconfigured(tls.as_ref().clone())
            .https_only(true)
            .build()
            .map_err(|_| OperationError::Unavailable)?;
        Self::with(client, config)
    }
    fn client() -> reqwest::ClientBuilder {
        reqwest::Client::builder()
            .http1_only()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .timeout(TRANSFER)
    }
    fn with(client: reqwest::Client, config: &OffsiteConfig) -> Result<Self, OperationError> {
        let bytes = files::private_file(&config.credential_file, 4096)?;
        let credentials: Credentials =
            serde_json::from_slice(&bytes).map_err(|_| OperationError::InvalidConfiguration)?;
        if credentials.access_key_id.is_empty() || credentials.secret_access_key.is_empty() {
            return Err(OperationError::InvalidConfiguration);
        }
        Ok(Self {
            client,
            config: config.clone(),
            credentials,
        })
    }
    #[cfg(test)]
    pub(super) fn fixture(config: &OffsiteConfig) -> Self {
        // The fixture is plain HTTP on loopback; production clients refuse that.
        let tls =
            rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(crate::tls_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(rustls::RootCertStore::empty())
                .with_no_client_auth();
        let client = Self::client()
            .tls_backend_preconfigured(tls)
            .build()
            .unwrap();
        Self::with(client, config).unwrap()
    }
    async fn send(
        &self,
        method: Method,
        path_and_query: &str,
        body: Option<(std::fs::File, u64, &str)>,
    ) -> Result<Response, OperationError> {
        let url = format!(
            "{}/{}{path_and_query}",
            self.config.endpoint, self.config.bucket
        );
        // An object is only ever created. An existing name is reported, never replaced.
        let headers: &[(&str, &str)] = if body.is_some() {
            &[("if-none-match", "*")]
        } else {
            &[]
        };
        let signed = signature(
            &self.credentials,
            &self.config.region,
            SystemTime::now(),
            method.as_str(),
            &url,
            headers,
            body.as_ref().map_or(EMPTY, |b| b.2),
        )?;
        let mut request = self.client.request(method, &url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        for (name, value) in signed {
            let mut value =
                header::HeaderValue::from_str(&value).map_err(|_| OperationError::Integrity)?;
            value.set_sensitive(true);
            request = request.header(name, value);
        }
        if let Some((file, bytes, _)) = body {
            request = request
                .header(header::CONTENT_LENGTH, bytes)
                .body(tokio::fs::File::from_std(file));
        }
        request
            .send()
            .await
            .map_err(|_| OperationError::Unavailable)
    }
    async fn put(
        &self,
        key: &str,
        file: std::fs::File,
        bytes: u64,
        sha256: &str,
    ) -> Result<(), OperationError> {
        let response = self
            .send(Method::PUT, &format!("/{key}"), Some((file, bytes, sha256)))
            .await?;
        match response.status() {
            // Already stored, for example by an attempt whose answer was lost. A bucket with a
            // retention lock may answer 409 instead of 412. The caller reads the object back
            // either way, so an answer with another cause is not taken as success.
            StatusCode::PRECONDITION_FAILED | StatusCode::CONFLICT => Ok(()),
            status => accepted(status),
        }
    }
    async fn get(&self, key: &str) -> Result<Response, OperationError> {
        let response = self.send(Method::GET, &format!("/{key}"), None).await?;
        accepted(response.status())?;
        Ok(response)
    }
    /// SHA-256 of a stored object. An object longer than `bytes` is refused early.
    async fn stored_digest(&self, key: &str, bytes: u64) -> Result<String, OperationError> {
        let mut response = self.get(key).await?;
        let (mut digest, mut length) = (Sha256::new(), 0);
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| OperationError::Unavailable)?
        {
            length += chunk.len() as u64;
            if length > bytes {
                return Err(OperationError::Integrity);
            }
            digest.update(&chunk);
        }
        Ok(hex(&digest.finalize()))
    }
    /// Every copy in the bucket, newest first. Foreign names are ignored.
    async fn list(&self) -> Result<Vec<OffsitePoint>, OperationError> {
        let mut points = Vec::new();
        for class in [BackupClass::Frequent, BackupClass::Daily] {
            let mut after = String::new();
            for page in 0.. {
                if page == MAX_PAGES {
                    return Err(OperationError::ResourceLimit);
                }
                let mut query = url::form_urlencoded::Serializer::new(String::new());
                query
                    .append_pair("list-type", "2")
                    .append_pair("prefix", &format!("{}/", class.name()));
                if !after.is_empty() {
                    query.append_pair("start-after", &after);
                }
                let mut response = self
                    .send(Method::GET, &format!("?{}", query.finish()), None)
                    .await?;
                accepted(response.status())?;
                let mut body = Vec::new();
                while let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|_| OperationError::Unavailable)?
                {
                    body.extend_from_slice(&chunk);
                    if body.len() > MAX_LISTING {
                        return Err(OperationError::ResourceLimit);
                    }
                }
                let body = String::from_utf8(body).map_err(|_| OperationError::Integrity)?;
                if !body.contains("<ListBucketResult") {
                    return Err(OperationError::Integrity);
                }
                // Our names contain no character that XML escapes.
                let keys: Vec<&str> = body
                    .split("<Key>")
                    .skip(1)
                    .filter_map(|rest| rest.split_once("</Key>").map(|(key, _)| key))
                    .collect();
                points.extend(keys.iter().filter_map(|key| OffsitePoint::parse(key)));
                if !body.contains("<IsTruncated>true</IsTruncated>") {
                    break;
                }
                let last = keys.last().ok_or(OperationError::Integrity)?;
                if *last <= after.as_str() {
                    return Err(OperationError::Integrity);
                }
                after = (*last).to_owned();
            }
        }
        points.sort_by(|a, b| (b.created_at, &b.id).cmp(&(a.created_at, &a.id)));
        Ok(points)
    }
    /// Streams one copy into a private directory. The caller authenticates it afterwards.
    async fn download(
        &self,
        point: &OffsitePoint,
        directory: PrivateDirectory,
    ) -> Result<(), OperationError> {
        let mut response = self.get(&point.key()).await?;
        let (sender, receiver) = tokio::sync::mpsc::channel(4);
        let name = format!("{}{SUFFIX}", point.id);
        let writer = tokio::task::spawn_blocking(move || {
            let incoming = Incoming {
                receiver,
                chunk: Vec::new(),
                position: 0,
            };
            // One byte above the limit is stored at most; authentication then refuses it.
            directory.publish_from(&name, &mut incoming.take(MAX_ENVELOPE as u64 + 1))
        });
        loop {
            let chunk = response.chunk().await;
            let end = !matches!(chunk, Ok(Some(_)));
            let message = match chunk {
                Ok(Some(chunk)) => Some(chunk.to_vec()),
                Ok(None) => break,
                Err(_) => None,
            };
            if sender.send(message).await.is_err() || end {
                break;
            }
        }
        drop(sender);
        writer.await.map_err(|_| OperationError::Storage)?
    }
}
/// Downloaded chunks as a blocking reader. `None` marks a failed transfer.
struct Incoming {
    receiver: tokio::sync::mpsc::Receiver<Option<Vec<u8>>>,
    chunk: Vec<u8>,
    position: usize,
}
impl Read for Incoming {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.position == self.chunk.len() {
            match self.receiver.blocking_recv() {
                Some(Some(chunk)) => (self.chunk, self.position) = (chunk, 0),
                Some(None) => return Err(io::Error::other("transfer interrupted")),
                None => return Ok(0),
            }
        }
        let n = out.len().min(self.chunk.len() - self.position);
        out[..n].copy_from_slice(&self.chunk[self.position..self.position + n]);
        self.position += n;
        Ok(n)
    }
}
fn accepted(status: StatusCode) -> Result<(), OperationError> {
    match status {
        StatusCode::OK => Ok(()),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(OperationError::Unauthorized),
        _ => Err(OperationError::Unavailable),
    }
}
/// Headers of AWS Signature Version 4 for one request, `x-amz-content-sha256` included.
fn signature(
    credentials: &Credentials,
    region: &str,
    time: SystemTime,
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    sha256: &str,
) -> Result<Vec<(String, String)>, OperationError> {
    let invalid = |_| OperationError::Integrity;
    let mut settings = SigningSettings::default();
    settings.payload_checksum_kind = PayloadChecksumKind::XAmzSha256;
    settings.percent_encoding_mode = PercentEncodingMode::Single;
    settings.uri_path_normalization_mode = UriPathNormalizationMode::Disabled;
    let identity = aws_credential_types::Credentials::new(
        &*credentials.access_key_id,
        &*credentials.secret_access_key,
        None,
        None,
        "rolvya-offsite",
    )
    .into();
    let parameters = v4::SigningParams::builder()
        .identity(&identity)
        .region(region)
        .name("s3")
        .time(time)
        .settings(settings)
        .build()
        .map_err(|_| OperationError::Integrity)?
        .into();
    let request = SignableRequest::new(
        method,
        url,
        headers.iter().copied(),
        SignableBody::Precomputed(sha256.to_owned()),
    )
    .map_err(invalid)?;
    let (instructions, _) = sign(request, &parameters).map_err(invalid)?.into_parts();
    Ok(instructions
        .headers()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect())
}
impl HostOperator {
    /// Copies the newest point of each class that has no recorded copy yet. Points missed
    /// during an outage are not sent later: the newest ones contain their data.
    pub async fn copy_offsite(&self) -> Result<Vec<OffsiteReceipt>, OperationError> {
        let config = self
            .config
            .offsite_backup
            .as_ref()
            .ok_or(OperationError::InvalidConfiguration)?;
        self.copy_offsite_with(config, || Bucket::open(config))
            .await
    }
    pub(super) async fn copy_offsite_with(
        &self,
        config: &OffsiteConfig,
        bucket: impl FnOnce() -> Result<Bucket, OperationError>,
    ) -> Result<Vec<OffsiteReceipt>, OperationError> {
        self.config.validate_host()?;
        let local = FilesystemDestination::open(&self.config.backup_destination)?;
        let identity = config.identity();
        let mut due = Vec::new();
        for class in [BackupClass::Frequent, BackupClass::Daily] {
            let Some(row) = newest_unretired(&self.store, &local, class).await? else {
                continue;
            };
            let id: String = row.try_get("request_id")?;
            if !self.copied(&id, &identity).await? {
                due.push((class, id, row));
            }
        }
        let mut receipts = Vec::new();
        if due.is_empty() {
            return Ok(receipts);
        }
        let bucket = bucket()?;
        let key = BackupKey::load(&self.config.backup_key)?;
        for (class, id, row) in due {
            // Never spread a damaged point.
            let point = recorded_point(&local, &key, class, &row).await?;
            let object = OffsitePoint {
                id: id.clone(),
                class: class.name(),
                created_at: point.manifest.created_at,
            }
            .key();
            let file = local.file(&id)?;
            let bytes = file.metadata().map_err(|_| OperationError::Storage)?.len();
            bucket.put(&object, file, bytes, &point.digest).await?;
            if bucket.stored_digest(&object, bytes).await? != point.digest {
                return Err(OperationError::Integrity);
            }
            one(
                sqlx::query("INSERT INTO controller_backup_copies VALUES(?,?,?)")
                    .bind(&id)
                    .bind(&identity)
                    .bind(now()?)
                    .execute(&self.store.pool)
                    .await?
                    .rows_affected(),
            )?;
            receipts.push(OffsiteReceipt {
                id,
                class: class.name(),
                envelope_sha256: point.digest,
                destination: identity.clone(),
            });
        }
        Ok(receipts)
    }
    /// Whether this host keeps no local copies and the point has a recorded one outside.
    pub(super) async fn only_offsite(&self, id: &str) -> Result<bool, OperationError> {
        match &self.config.offsite_backup {
            Some(offsite) if !offsite.keep_local => self.copied(id, &offsite.identity()).await,
            _ => Ok(false),
        }
    }
    async fn copied(&self, id: &str, identity: &str) -> Result<bool, OperationError> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM controller_backup_copies WHERE request_id=? AND destination=?)",
        )
        .bind(id)
        .bind(identity)
        .fetch_one(&self.store.pool)
        .await?)
    }
    /// `not_configured`, `never`, `stale` or `recent`: whether the newest local points are
    /// recorded as copied, with the time of one scheduled backup to do it. No network access.
    pub(super) async fn offsite_state(&self) -> Result<&'static str, OperationError> {
        let Some(config) = &self.config.offsite_backup else {
            return Ok("not_configured");
        };
        let identity = config.identity();
        let any: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM controller_backup_copies WHERE destination=?)",
        )
        .bind(&identity)
        .fetch_one(&self.store.pool)
        .await?;
        if !any {
            return Ok("never");
        }
        let local = FilesystemDestination::open(&self.config.backup_destination)?;
        for class in [BackupClass::Frequent, BackupClass::Daily] {
            if let Some(row) = newest_unretired(&self.store, &local, class).await?
                && row.try_get::<i64, _>("recorded_at")? < now()? - backup::FREQUENT_SECONDS
                && !self.copied(row.try_get("request_id")?, &identity).await?
            {
                return Ok("stale");
            }
        }
        Ok("recent")
    }
    /// Lists the copies, newest first. Needs no controller database: it serves a new host.
    pub async fn list_offsite(
        config: &DeploymentConfig,
    ) -> Result<Vec<OffsitePoint>, OperationError> {
        let offsite = config
            .offsite_backup
            .as_ref()
            .ok_or(OperationError::InvalidConfiguration)?;
        Bucket::open(offsite)?.list().await
    }
    /// Downloads one copy into an existing private directory and authenticates all of it with
    /// the backup key. `restore-db` then takes that directory as its source.
    pub async fn fetch_offsite(
        config: &DeploymentConfig,
        id: &str,
        directory: &Path,
    ) -> Result<OffsitePoint, OperationError> {
        let offsite = config
            .offsite_backup
            .as_ref()
            .ok_or(OperationError::InvalidConfiguration)?;
        Self::fetch_offsite_with(config, &Bucket::open(offsite)?, id, directory).await
    }
    pub(super) async fn fetch_offsite_with(
        config: &DeploymentConfig,
        bucket: &Bucket,
        id: &str,
        directory: &Path,
    ) -> Result<OffsitePoint, OperationError> {
        let key = BackupKey::load(&config.backup_key)?;
        let point = bucket
            .list()
            .await?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or(OperationError::InvalidConfiguration)?;
        bucket
            .download(&point, PrivateDirectory::open(directory)?)
            .await?;
        let local = FilesystemDestination::open(directory)?;
        let matches = verified(&local, &key, id).await.is_ok_and(|opened| {
            let m = &opened.manifest;
            m.id == id && m.class.name() == point.class && m.created_at == point.created_at
        });
        if !matches {
            local.delete(id).await?;
            return Err(OperationError::Integrity);
        }
        Ok(point)
    }
}
#[cfg(test)]
impl Bucket {
    pub(super) async fn listed(&self) -> Vec<OffsitePoint> {
        self.list().await.unwrap()
    }
}
/// AWS's published example "GET Object" for Signature Version 4.
#[cfg(test)]
#[test]
fn the_signature_matches_the_published_example() {
    let credentials = Credentials {
        access_key_id: "AKIAIOSFODNN7EXAMPLE".to_owned(),
        secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_owned(),
    };
    let headers = signature(
        &credentials,
        "us-east-1",
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_369_353_600),
        "GET",
        "https://examplebucket.s3.amazonaws.com/test.txt",
        &[("range", "bytes=0-9")],
        EMPTY,
    )
    .unwrap();
    let authorization = &headers.iter().find(|h| h.0 == "authorization").unwrap().1;
    assert!(
        authorization.ends_with(
            "Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        ),
        "{authorization}"
    );
}
