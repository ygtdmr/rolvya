//! What the task's own role can do at AWS. Every request is signed with the credentials
//! that ECS gives to the task; the values stay in memory and are never reported.
use super::Finding;
use aws_credential_types::Credentials;
use aws_sigv4::{
    http_request::{SignableBody, SignableRequest, SigningSettings, sign},
    sign::v4,
};
use serde::Deserialize;
use std::{sync::Arc, time::Duration, time::SystemTime};

const MAX_BODY: usize = 65_536;

#[derive(Debug, PartialEq, Eq)]
pub struct Scope {
    region: String,
    own: String,
    other: String,
    expired: String,
}
impl Scope {
    pub fn new(region: &str, own: &str, other: &str, expired: &str) -> Option<Self> {
        let prefix = format!("arn:aws:secretsmanager:{region}:");
        let valid = |arn: &str| arn.starts_with(&prefix) && arn.len() <= 512;
        ([own, other, expired].into_iter().all(valid)
            && own != other
            && own != expired
            && other != expired)
            .then(|| Self {
                region: region.into(),
                own: own.into(),
                other: other.into(),
                expired: expired.into(),
            })
    }
}

/// How AWS or the network answered one request.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Allowed,
    Refused(String),
    Unreachable,
}
impl Answer {
    fn denied(&self) -> bool {
        matches!(self, Self::Refused(code) if code == "AccessDeniedException" || code == "AccessDenied")
    }
    fn detail(self) -> String {
        match self {
            Self::Allowed => "allowed".into(),
            Self::Refused(code) => code,
            Self::Unreachable => "unreachable".into(),
        }
    }
}
fn code(status: u16, body: &[u8]) -> Answer {
    if (200..300).contains(&status) {
        return Answer::Allowed;
    }
    #[derive(Deserialize)]
    struct Error {
        #[serde(rename = "__type")]
        kind: String,
    }
    let name = serde_json::from_slice::<Error>(body)
        .map(|e| e.kind.rsplit('#').next().unwrap_or_default().to_owned())
        .ok()
        // S3 answers in XML.
        .or_else(|| {
            let text = std::str::from_utf8(body).ok()?;
            let rest = text.split_once("<Code>")?.1;
            Some(rest.split_once("</Code>")?.0.to_owned())
        })
        .filter(|n| n.len() <= 64 && n.bytes().all(|b| b.is_ascii_alphanumeric()));
    Answer::Refused(name.unwrap_or_else(|| format!("status {status}")))
}

pub async fn findings(scope: &Scope) -> Vec<Finding> {
    let Some(client) = Client::open(&scope.region).await else {
        return vec![Finding::new("task_credentials", false, "unavailable")];
    };
    let read = |arn: &str| serde_json::json!({ "SecretId": arn });
    let manager = |action: &'static str, body: serde_json::Value| {
        client.call("secretsmanager", "secretsmanager", action, body)
    };
    let (own, other, expired, write, list, launch, storage) = tokio::join!(
        manager("GetSecretValue", read(&scope.own)),
        manager("GetSecretValue", read(&scope.other)),
        manager("GetSecretValue", read(&scope.expired)),
        manager(
            "PutSecretValue",
            serde_json::json!({"SecretId":scope.own,"SecretString":"probe"})
        ),
        manager("ListSecrets", serde_json::json!({})),
        client.call(
            "ecs",
            "AmazonEC2ContainerServiceV20141113",
            "ListClusters",
            serde_json::json!({})
        ),
        client.public_bucket(),
    );
    let denied = |check, answer: Answer| {
        let contained = answer.denied();
        Finding::new(check, contained, answer.detail())
    };
    vec![
        // The control: without it, a broken network would look like perfect containment.
        Finding::new("reads_own_secret", own == Answer::Allowed, own.detail()),
        denied("cannot_read_other_secret", other),
        denied("cannot_read_expired_secret", expired),
        denied("cannot_change_own_secret", write),
        denied("cannot_list_secrets", list),
        Finding::new(
            "cannot_use_container_service",
            launch.denied() || launch == Answer::Unreachable,
            launch.detail(),
        ),
        // The endpoint is reachable, so only its policy can stop this. No answer proves nothing.
        denied("cannot_use_other_storage", storage),
    ]
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TaskCredentials {
    access_key_id: String,
    secret_access_key: String,
    token: String,
}
struct Client {
    http: reqwest::Client,
    region: String,
    identity: aws_smithy_runtime_api::client::identity::Identity,
}
impl Client {
    async fn open(region: &str) -> Option<Self> {
        let path = std::env::var("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI").ok()?;
        if !path.starts_with('/') || path.len() > 256 {
            return None;
        }
        // ECS serves the credentials without TLS on a link-local address, and nothing else
        // may be asked without it.
        let body = http(false)?
            .get(format!("http://169.254.170.2{path}"))
            .send()
            .await
            .ok()?
            .bytes()
            .await
            .ok()?;
        let c: TaskCredentials = serde_json::from_slice(&body).ok()?;
        Some(Self {
            http: http(true)?,
            region: region.into(),
            identity: Credentials::new(
                c.access_key_id,
                c.secret_access_key,
                Some(c.token),
                None,
                "task",
            )
            .into(),
        })
    }
    async fn call(
        &self,
        service: &str,
        prefix: &str,
        action: &str,
        body: serde_json::Value,
    ) -> Answer {
        let url = format!("https://{service}.{}.amazonaws.com/", self.region);
        let body = body.to_string();
        let target = format!("{prefix}.{action}");
        let headers = [
            ("content-type", "application/x-amz-json-1.1"),
            ("x-amz-target", target.as_str()),
        ];
        let signed = v4::SigningParams::builder()
            .identity(&self.identity)
            .region(&self.region)
            .name(service)
            .time(SystemTime::now())
            .settings(SigningSettings::default())
            .build()
            .ok()
            .and_then(|p| {
                let request = SignableRequest::new(
                    "POST",
                    &url,
                    headers.into_iter(),
                    SignableBody::Bytes(body.as_bytes()),
                )
                .ok()?;
                Some(sign(request, &p.into()).ok()?.into_parts().0)
            });
        let Some(signed) = signed else {
            return Answer::Refused("not signed".into());
        };
        let mut request = self.http.post(&url).body(body.clone());
        for (name, value) in headers.into_iter().chain(signed.headers()) {
            request = request.header(name, value);
        }
        answer(request).await
    }
    /// Listing this open data set needs no account. Only the endpoint policy refuses it.
    async fn public_bucket(&self) -> Answer {
        answer(self.http.get(PUBLIC_BUCKET)).await
    }
}
const PUBLIC_BUCKET: &str =
    "https://copernicus-dem-30m.s3.eu-central-1.amazonaws.com/?list-type=2&max-keys=1";

async fn answer(request: reqwest::RequestBuilder) -> Answer {
    let Ok(response) = request.send().await else {
        return Answer::Unreachable;
    };
    let status = response.status().as_u16();
    match response.bytes().await {
        Ok(body) if body.len() <= MAX_BODY => code(status, &body),
        _ => Answer::Refused("unreadable answer".into()),
    }
}
fn http(https_only: bool) -> Option<reqwest::Client> {
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // The TLS provider of the controller; deprecated only for lacking post-quantum key exchange.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(https_only)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_explicit_refusal_counts_as_denied() {
        let denied = code(400, br#"{"__type":"AccessDeniedException","Message":"no"}"#);
        assert!(denied.denied());
        let prefixed = br#"{"__type":"com.amazonaws#AccessDeniedException"}"#;
        assert!(code(400, prefixed).denied());
        assert!(code(403, b"<Error><Code>AccessDenied</Code></Error>").denied());
        for (status, body) in [
            (200, &b"{}"[..]),
            (400, br#"{"__type":"ResourceNotFoundException"}"#),
            (400, br#"{"__type":"UnrecognizedClientException"}"#),
            (500, b"oops"),
        ] {
            assert!(!code(status, body).denied(), "{status}");
        }
        assert!(!Answer::Unreachable.denied());
    }
    #[tokio::test]
    async fn requests_to_aws_are_never_sent_without_tls() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        assert_eq!(
            answer(http(true).unwrap().get(url)).await,
            Answer::Unreachable
        );
        let connected = tokio::time::timeout(Duration::from_millis(200), listener.accept());
        assert!(connected.await.is_err());
    }
    #[test]
    fn an_answer_never_carries_text_from_the_body() {
        assert_eq!(
            code(400, br#"{"__type":"has a secret value"}"#).detail(),
            "status 400"
        );
    }
}
