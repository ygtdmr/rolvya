//! Fargate-only credential source: select the official ECS provider alone, with a
//! connector that cannot follow environment URLs, profiles, proxies or redirects.
//! Effective remote role confinement remains a separate production gate.
use super::*;
use aws_smithy_runtime_api::client::{
    http::{
        HttpConnector, HttpConnectorFuture, SharedHttpClient, SharedHttpConnector, http_client_fn,
    },
    orchestrator::{HttpRequest, HttpResponse},
    result::ConnectorError,
};
use aws_smithy_types::body::SdkBody;
use std::time::Duration;
use zeroize::Zeroizing;
pub struct VerifierTaskLoader {
    _private: (),
}
impl VerifierTaskLoader {
    pub fn from_verified_fargate() -> Result<Self, E> {
        Err(E::SecureDeliveryUnverified)
    }
    pub async fn load(
        &self,
        p: &ProtectedDelivery,
        now: i64,
    ) -> Result<super::verifier::VerifierCredential, E> {
        let source = TaskRoleSource::capture()?;
        let http = SharedHttpConnector::new(MetadataOnly::new(source.path.clone())?);
        let credentials = source
            .credentials(http_client_fn(move |_, _| http.clone()))
            .await?;
        let bytes = super::super::secrets_sdk::SecretSdk::new(p, credentials)?
            .fetch_payload(now)
            .await?;
        super::verifier::VerifierCredential::parse(p, bytes.as_bytes(), now)
    }
}
struct TaskRoleSource {
    path: String,
}
impl TaskRoleSource {
    fn capture() -> Result<Self, E> {
        for name in [
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
            "AWS_CONTAINER_AUTHORIZATION_TOKEN",
            "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_SESSION_TOKEN",
            "AWS_PROFILE",
            "AWS_DEFAULT_PROFILE",
            "AWS_SHARED_CREDENTIALS_FILE",
            "AWS_CONFIG_FILE",
            "AWS_WEB_IDENTITY_TOKEN_FILE",
            "AWS_ROLE_ARN",
        ] {
            if std::env::var_os(name).is_some() {
                return Err(E::UnverifiedControllerAuthority);
            }
        }
        let path = std::env::var("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI")
            .map_err(|_| E::UnverifiedControllerAuthority)?;
        validate_path(&path, CREDENTIALS)?;
        Ok(Self { path })
    }
    async fn credentials(
        &self,
        transport: SharedHttpClient,
    ) -> Result<aws_credential_types::Credentials, E> {
        // Fail before the SDK can read token files or log invalid token overrides.
        if Self::capture()?.path != self.path {
            return Err(E::ScopeMismatch);
        }
        let config = aws_config::provider_config::ProviderConfig::empty()
            .with_http_client(transport)
            .with_retry_config(
                aws_sdk_ecs::config::retry::RetryConfig::standard().with_max_attempts(1),
            );
        let provider = aws_config::ecs::EcsCredentialsProvider::builder()
            .configure(&config)
            .connect_timeout(Duration::from_secs(1))
            .read_timeout(Duration::from_secs(1))
            .build();
        tokio::time::timeout(Duration::from_secs(3), provider.credentials())
            .await
            .map_err(|_| E::Transient)?
            .map_err(|_| E::UnverifiedControllerAuthority)
    }
}
const CREDENTIALS: &str = "/v2/credentials/";
const CONTAINER: &str = "/v4/";
fn validate_path(path: &str, prefix: &str) -> Result<(), E> {
    let id = path.strip_prefix(prefix).ok_or(E::ScopeMismatch)?;
    if id.is_empty()
        || id.len() > 128
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(E::ScopeMismatch);
    }
    Ok(())
}
#[derive(Clone)]
struct MetadataOnly {
    path: String,
    http: reqwest::Client,
}
impl std::fmt::Debug for MetadataOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FargateTaskCredentialEndpoint([redacted])")
    }
}
impl MetadataOnly {
    fn new(path: String) -> Result<Self, E> {
        Self::open(path, CREDENTIALS)
    }
    /// The task's own container description; the same address, without credentials.
    fn container(path: String) -> Result<Self, E> {
        Self::open(path, CONTAINER)
    }
    fn open(path: String, prefix: &str) -> Result<Self, E> {
        validate_path(&path, prefix)?;
        let tls =
            crate::controller_keys::worker_auth::https::tls::client().map_err(|_| E::Transient)?;
        Ok(Self {
            path,
            http: reqwest::Client::builder()
                .tls_backend_preconfigured(tls.as_ref().clone())
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(1))
                .timeout(Duration::from_secs(2))
                .build()
                .map_err(|_| E::Transient)?,
        })
    }
    fn check(&self, r: &http::Request<SdkBody>) -> Result<url::Url, E> {
        let url = url::Url::parse(&r.uri().to_string()).map_err(|_| E::ScopeMismatch)?;
        if r.method() != http::Method::GET
            || url.scheme() != "http"
            || url.host_str() != Some("169.254.170.2")
            || url.port().is_some()
            || url.path() != self.path
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || r.headers().contains_key("authorization")
            || r.body().bytes().is_some_and(|b| !b.is_empty())
        {
            return Err(E::ScopeMismatch);
        }
        Ok(url)
    }
    async fn get(&self) -> Result<Zeroizing<Vec<u8>>, E> {
        let request = http::Request::builder()
            .uri(format!("http://169.254.170.2{}", self.path))
            .body(SdkBody::empty())
            .map_err(|_| E::InvalidInput)?;
        self.send(self.check(&request)?).await
    }
    async fn send(&self, uri: url::Url) -> Result<Zeroizing<Vec<u8>>, E> {
        let mut response = self.http.get(uri).send().await.map_err(|_| E::Transient)?;
        if response.status() != 200 || response.content_length().is_some_and(|v| v > 16384) {
            return Err(E::ResourceLimit);
        }
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(part) = response.chunk().await.map_err(|_| E::Transient)? {
            if bytes.len() + part.len() > 16384 {
                return Err(E::ResourceLimit);
            }
            bytes.extend_from_slice(&part)
        }
        Ok(bytes)
    }
}
impl HttpConnector for MetadataOnly {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let c = self.clone();
        HttpConnectorFuture::new(async move {
            let r = request.try_into_http1x().map_err(|_| failure())?;
            let uri = c.check(&r).map_err(|_| failure())?;
            let bytes = c.send(uri).await.map_err(|_| failure())?;
            HttpResponse::try_from(
                http::Response::builder()
                    .status(200)
                    .body(SdkBody::from(axum::body::Bytes::from_owner(
                        crate::controller_keys::worker_auth::https::tls::SecretBytes(bytes),
                    )))
                    .map_err(|_| failure())?,
            )
            .map_err(|_| failure())
        })
    }
}
fn failure() -> ConnectorError {
    ConnectorError::user(Box::new(E::UnverifiedControllerAuthority))
}
/// Labels of the container in its task definition. They are addresses, not proof.
pub(super) const CONTROLLER_LABEL: &str = "rolvya.controller";
pub(super) const SECRET_LABEL: &str = "rolvya.bootstrap-secret";
const TASK_LABEL: &str = "com.amazonaws.ecs.task-arn";
/// Longer than the controller's launch and delivery window of 90 s would be useless.
const DELIVERY_LIMIT: Duration = Duration::from_secs(90);
const DELIVERY_INTERVAL: Duration = Duration::from_secs(2);
/// What a started task needs to find its controller and its one-use secret. Everything
/// here is public and grants nothing: the controller checks the proof, the task and its
/// own launch record, and its production delivery gate stays closed.
pub struct TaskBootstrapLoader {
    source: TaskRoleSource,
    task: TaskArn,
    secret: SecretArn,
    controller: String,
}
impl TaskBootstrapLoader {
    pub async fn for_current_task() -> Result<Self, E> {
        let source = TaskRoleSource::capture()?;
        let uri = std::env::var("ECS_CONTAINER_METADATA_URI_V4").map_err(|_| E::TaskNotVisible)?;
        let path = uri
            .strip_prefix("http://169.254.170.2")
            .ok_or(E::ScopeMismatch)?;
        let document = MetadataOnly::container(path.to_owned())?.get().await?;
        Self::parse(source, &document)
    }
    fn parse(source: TaskRoleSource, container: &[u8]) -> Result<Self, E> {
        #[derive(serde::Deserialize)]
        struct Container {
            #[serde(rename = "Labels")]
            labels: std::collections::BTreeMap<String, String>,
        }
        let Container { labels } =
            serde_json::from_slice(container).map_err(|_| E::TaskNotVisible)?;
        let label = |name: &str| labels.get(name).ok_or(E::UnconfiguredAccount);
        let task = TaskArn::parse(label(TASK_LABEL)?)?;
        let secret = SecretArn::parse(label(SECRET_LABEL)?)?;
        if secret.partition() != task.partition()
            || secret.account() != task.account()
            || secret.region() != task.region()
        {
            return Err(E::ScopeMismatch);
        }
        Ok(Self {
            source,
            task,
            secret,
            controller: label(CONTROLLER_LABEL)?.clone(),
        })
    }
    pub fn controller(&self) -> &str {
        &self.controller
    }
    /// The controller can deliver only after it knows the task, so the secret is
    /// normally still empty at the first read. A value that names another task, secret
    /// or version ends the wait at once.
    pub async fn wait(
        &self,
        clock: &impl crate::admission::Clock,
    ) -> Result<DeliveredPossession, E> {
        let end = tokio::time::Instant::now() + DELIVERY_LIMIT;
        loop {
            let now = clock.now().map_err(|_| E::InvalidInput)?;
            let error = match self.read(now).await {
                Err(
                    e @ (E::Transient
                    | E::Throttled
                    | E::ExpiredEvidence
                    | E::UnverifiedControllerAuthority),
                ) => e,
                other => return other,
            };
            if tokio::time::Instant::now() + DELIVERY_INTERVAL >= end {
                return Err(error);
            }
            tokio::time::sleep(DELIVERY_INTERVAL).await;
        }
    }
    async fn read(&self, now: i64) -> Result<DeliveredPossession, E> {
        let connector = SharedHttpConnector::new(MetadataOnly::new(self.source.path.clone())?);
        let credentials = self
            .source
            .credentials(http_client_fn(move |_, _| connector.clone()))
            .await?;
        super::super::secrets_sdk::first_read(
            &self.secret,
            &self.task,
            credentials,
            super::super::secrets_sdk::first_read_http(&self.secret)?,
            now,
        )
        .await
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_metadata_path_and_transport_reject_ambient_url_and_authority() {
        for path in [
            "/v2/credentials/",
            "/v2/credentials/../root",
            "/v2/credentials/id?x=y",
            "https://attacker.invalid/x",
        ] {
            assert!(validate_path(path, CREDENTIALS).is_err())
        }
        let c = MetadataOnly::new("/v2/credentials/fixture".into()).unwrap();
        for uri in [
            "https://attacker.invalid/v2/credentials/fixture",
            "http://127.0.0.1/v2/credentials/fixture",
            "http://169.254.170.2/v2/credentials/other",
            "http://169.254.170.2/v2/credentials/fixture?x=y",
        ] {
            let req = http::Request::builder()
                .uri(uri)
                .body(SdkBody::empty())
                .unwrap();
            assert!(c.check(&req).is_err())
        }
        let req = http::Request::builder()
            .uri("http://169.254.170.2/v2/credentials/fixture")
            .body(SdkBody::empty())
            .unwrap();
        assert!(c.check(&req).is_ok());
    }
    const TASK: &str =
        "arn:aws:ecs:eu-central-1:123456789012:task/rolvya/0123456789abcdef0123456789abcdef";
    const SECRET: &str =
        "arn:aws:secretsmanager:eu-central-1:123456789012:secret:rolvya/bootstrap/attempt-a-AbCdEf";
    fn container(labels: serde_json::Value) -> Result<TaskBootstrapLoader, E> {
        let source = TaskRoleSource {
            path: "/v2/credentials/fixture".into(),
        };
        let document = serde_json::json!({"DockerId":"x","Name":"worker","Labels":labels});
        TaskBootstrapLoader::parse(source, document.to_string().as_bytes())
    }
    #[test]
    fn a_task_finds_its_controller_and_its_own_secret_in_its_labels() {
        let labels = serde_json::json!({
            "com.amazonaws.ecs.task-arn": TASK,
            "com.amazonaws.ecs.container-name": "worker",
            "rolvya.controller": "https://controller.example/",
            "rolvya.bootstrap-secret": SECRET,
        });
        let found = container(labels.clone()).unwrap();
        assert_eq!(found.controller(), "https://controller.example/");
        assert_eq!(found.task.as_str(), TASK);
        assert_eq!(found.secret.as_str(), SECRET);
        for name in [TASK_LABEL, SECRET_LABEL, CONTROLLER_LABEL] {
            let mut missing = labels.clone();
            missing.as_object_mut().unwrap().remove(name);
            assert!(container(missing).is_err(), "{name}");
        }
        for (from, to) in [
            ("eu-central-1", "eu-west-1"),
            ("123456789012", "210987654321"),
        ] {
            let mut other = labels.clone();
            other[SECRET_LABEL] = SECRET.replace(from, to).into();
            assert!(matches!(container(other), Err(E::ScopeMismatch)));
        }
    }
    #[test]
    fn the_container_description_has_its_own_exact_address() {
        assert!(MetadataOnly::container("/v4/0123456789abcdef-0123456789".into()).is_ok());
        for path in [
            "/v4/",
            "/v4/x/task",
            "/v2/credentials/x",
            "/v4/x?y",
            ".invalid/v4/x",
        ] {
            assert!(MetadataOnly::container(path.into()).is_err(), "{path}");
        }
    }
    #[tokio::test]
    async fn official_ecs_provider_child() {
        if std::env::var("ROLVYA_PRIVATE_TASK_LOADER_CHILD")
            .ok()
            .as_deref()
            != Some("1")
        {
            return;
        }
        #[derive(Clone, Debug)]
        struct Fake;
        impl HttpConnector for Fake {
            fn call(&self, r: HttpRequest) -> HttpConnectorFuture {
                HttpConnectorFuture::new(async move {
                    let r = r.try_into_http1x().unwrap();
                    MetadataOnly::new("/v2/credentials/fixture".into())
                        .unwrap()
                        .check(&r)
                        .unwrap();
                    let marker = super::super::super::super::new_id().unwrap();
                    let body = serde_json::json!({"AccessKeyId":format!("synthetic-{marker}"),"SecretAccessKey":super::super::super::super::new_id().unwrap(),"Token":super::super::super::super::new_id().unwrap(),"Expiration":"2099-01-01T00:00:00Z"});
                    Ok(HttpResponse::try_from(
                        http::Response::builder()
                            .status(200)
                            .body(SdkBody::from(body.to_string()))
                            .unwrap(),
                    )
                    .unwrap())
                })
            }
        }
        let c = SharedHttpConnector::new(Fake);
        let source = TaskRoleSource::capture().unwrap();
        let credentials = source
            .credentials(http_client_fn(move |_, _| c.clone()))
            .await
            .unwrap();
        assert!(credentials.access_key_id().starts_with("synthetic-"));
    }
    #[test]
    fn official_provider_isolated_from_host_profiles_and_secrets() {
        let status=std::process::Command::new(std::env::current_exe().unwrap()).env_clear().env("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI","/v2/credentials/fixture").env("ROLVYA_PRIVATE_TASK_LOADER_CHILD","1").args(["--exact","controller_keys::worker_auth::aws_fargate::execution::task_loader::tests::official_ecs_provider_child","--nocapture"]).status().unwrap();
        assert!(status.success());
    }
}
