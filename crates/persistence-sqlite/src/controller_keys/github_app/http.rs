//! Fixed-origin bounded HTTPS. A private fixture origin is compiled only in tests.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use zeroize::Zeroizing;
/// Accepted distance between the controller and GitHub clocks, the same margin the
/// App JWT gives `iat`. It also covers the lookup made after `now` was read.
const CLOCK_SKEW: i64 = 60;
pub(super) struct Api {
    client: Option<reqwest::Client>,
    origin: String,
    /// RC-04 in-process simulator; the field does not exist in production.
    #[cfg(feature = "offline-validation")]
    offline: Option<std::sync::Arc<super::offline::OfflineGitHub>>,
    #[cfg(test)]
    pub trace: std::sync::Mutex<Trace>,
}
/// Test evidence: the calls really made, and the tokens to revoke afterwards.
#[cfg(test)]
#[derive(Default)]
pub(super) struct Trace {
    pub calls: Vec<Call>,
    tokens: Vec<(Zeroizing<String>, String)>,
}
#[cfg(test)]
#[derive(Debug, Clone)]
pub(super) struct Call {
    /// Token purpose, or `app` for the App's own JWT. Never the credential.
    pub credential: String,
    pub method: Method,
    pub path: String,
    pub status: u16,
    /// GitHub's own statement of the permission this endpoint needs.
    pub accepted: Option<String>,
    /// GitHub's explanation of a refusal.
    pub message: Option<String>,
}
pub(super) struct Token {
    value: Zeroizing<String>,
    pub expires: i64,
    pub location: String,
}
impl Api {
    pub fn disabled() -> Self {
        Self {
            client: None,
            origin: "https://api.github.com".into(),
            #[cfg(feature = "offline-validation")]
            offline: None,
            #[cfg(test)]
            trace: Default::default(),
        }
    }
    /// Public PKI, the fixed GitHub origin and HTTPS only; no proxy or redirect.
    pub fn live() -> Result<Self, GitError> {
        use std::time::Duration;
        let tls = crate::controller_keys::worker_auth::https::tls::client()
            .map_err(|_| GitError::Unavailable)?;
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(tls.as_ref().clone())
            .https_only(true)
            .http1_only()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(2)
            .pool_idle_timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| GitError::Unavailable)?;
        Ok(Self {
            client: Some(client),
            ..Self::disabled()
        })
    }
    #[cfg(feature = "offline-validation")]
    pub fn offline(world: std::sync::Arc<super::offline::OfflineGitHub>) -> Self {
        Self {
            offline: Some(world),
            ..Self::disabled()
        }
    }
    #[cfg(feature = "offline-validation")]
    pub fn world(&self) -> Option<&super::offline::OfflineGitHub> {
        self.offline.as_deref()
    }
    #[cfg(test)]
    pub fn fixture(origin: String) -> Self {
        let tls =
            rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(crate::tls_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(rustls::RootCertStore::empty())
                .with_no_client_auth();
        Self {
            client: Some(
                reqwest::Client::builder()
                    .no_proxy()
                    .use_preconfigured_tls(tls)
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(std::time::Duration::from_secs(5))
                    .build()
                    .unwrap(),
            ),
            origin,
            #[cfg(feature = "offline-validation")]
            offline: None,
            trace: Default::default(),
        }
    }
    #[cfg(test)]
    fn observe(&self, method: Method, path: &str, bearer: &str, response: &reqwest::Response) {
        let mut trace = self.trace.lock().unwrap();
        let credential = trace
            .tokens
            .iter()
            .find(|(value, _)| value.as_str() == bearer)
            .map_or("app", |(_, purpose)| purpose)
            .to_owned();
        trace.calls.push(Call {
            credential,
            method,
            path: path.into(),
            status: response.status().as_u16(),
            accepted: response
                .headers()
                .get("x-accepted-github-permissions")
                .and_then(|v| v.to_str().ok())
                .map(Into::into),
            message: None,
        });
    }
    /// A call production never makes. Returns the status and body even when refused.
    #[cfg(test)]
    pub async fn probe(&self, t: &Token, m: Method, p: &str, b: Option<Value>) -> (u16, Value) {
        self.probe_with(&t.value, m, p, b).await
    }
    #[cfg(test)]
    async fn probe_with(
        &self,
        bearer: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut r = self
            .client
            .as_ref()
            .unwrap()
            .request(method.clone(), format!("{}{path}", self.origin))
            .bearer_auth(bearer)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28")
            .header("user-agent", "rolvya-trusted-remote-git");
        if let Some(b) = body {
            r = r
                .body(b.to_string())
                .header("content-type", "application/json");
        }
        let response = r.send().await.unwrap();
        self.observe(method, path, bearer, &response);
        let status = response.status().as_u16();
        let body = response.bytes().await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }
    /// Revokes every token this client received. Returns those still usable.
    #[cfg(test)]
    pub async fn revoke_tokens(&self) -> usize {
        let tokens = self.trace.lock().unwrap().tokens.clone();
        let mut usable = 0;
        for (value, _) in &tokens {
            let (status, _) = self
                .probe_with(value, Method::DELETE, "/installation/token", None)
                .await;
            // 401 (403 in the simulation): already revoked.
            usable += usize::from(![204, 401, 403].contains(&status));
        }
        usable
    }
    pub fn active(&self) -> Result<(), GitError> {
        #[cfg(feature = "offline-validation")]
        if self.offline.is_some() {
            return Ok(());
        }
        if self.client.is_none() {
            Err(GitError::LiveIntegrationDisabled)
        } else {
            Ok(())
        }
    }
    async fn raw(
        &self,
        method: Method,
        path: &str,
        bearer: &str,
        body: Option<Value>,
    ) -> Result<Zeroizing<Vec<u8>>, GitError> {
        self.active()?;
        if !path.starts_with('/')
            || path.contains("..")
            || path.contains('#')
            || path.contains('\\')
        {
            return Err(GitError::InvalidInput);
        }
        #[cfg(feature = "offline-validation")]
        if let Some(world) = &self.offline {
            return world.raw(&method, path, bearer, body.as_ref());
        }
        let mut auth = reqwest::header::HeaderValue::from_str(&format!("Bearer {bearer}"))
            .map_err(|_| GitError::Integrity)?;
        auth.set_sensitive(true);
        #[cfg(test)]
        let observed = method.clone();
        let mut r = self
            .client
            .as_ref()
            .ok_or(GitError::LiveIntegrationDisabled)?
            .request(method, format!("{}{path}", self.origin))
            .header("authorization", auth)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28")
            .header("user-agent", "rolvya-trusted-remote-git");
        if let Some(b) = body {
            r = r
                .body(serde_json::to_vec(&b).map_err(|_| GitError::InvalidInput)?)
                .header("content-type", "application/json");
        }
        let mut response = r.send().await.map_err(|_| GitError::UnknownOutcome)?;
        #[cfg(test)]
        self.observe(observed, path, bearer, &response);
        let throttled = response.headers().contains_key("retry-after")
            || response
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|h| h == "0");
        if let Some(e) = refused(response.status(), throttled) {
            #[cfg(test)]
            {
                let body = response.bytes().await.unwrap_or_default();
                let reply: Value = serde_json::from_slice(&body).unwrap_or_default();
                if let Some(call) = self.trace.lock().unwrap().calls.last_mut() {
                    call.message = Some(format!("{} {}", reply["message"], reply["errors"]));
                }
            }
            return Err(e);
        }
        if response
            .content_length()
            .is_some_and(|n| n > 2 * 1024 * 1024)
        {
            return Err(GitError::ResourceLimit);
        }
        let mut out = Zeroizing::new(Vec::new());
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| GitError::UnknownOutcome)?
        {
            if out.len() + chunk.len() > 2 * 1024 * 1024 {
                return Err(GitError::ResourceLimit);
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
    async fn json(
        &self,
        m: Method,
        p: &str,
        token: &str,
        b: Option<Value>,
    ) -> Result<Value, GitError> {
        let raw = self.raw(m, p, token, b).await?;
        serde_json::from_slice(&raw).map_err(|_| GitError::Integrity)
    }
    pub async fn token(
        &self,
        jwt: &str,
        b: &RepositoryBinding,
        now: i64,
        purpose: &str,
    ) -> Result<Token, GitError> {
        let installation = self
            .json(
                Method::GET,
                &format!("/app/installations/{}", b.installation.get()),
                jwt,
                None,
            )
            .await?;
        if installation["id"].as_i64() != Some(b.installation.get())
            || installation["app_id"].as_i64() != Some(b.app.get())
            || !installation.get("suspended_at").is_some_and(Value::is_null)
        {
            return Err(GitError::Revoked);
        }
        if installation["permissions"]
            != serde_json::to_value(&b.permissions).map_err(|_| GitError::InvalidInput)?
        {
            return Err(GitError::Denied);
        }
        let permissions = match purpose {
            "read" => json!({"contents":"read","metadata":"read"}),
            "publication" => json!({"contents":"write","metadata":"read"}),
            "pull_request" => json!({"contents":"read","metadata":"read","pull_requests":"write"}),
            _ => return Err(GitError::InvalidInput),
        };
        for (key, v) in permissions.as_object().ok_or(GitError::Integrity)? {
            let granted = installation["permissions"][key].as_str();
            if granted != v.as_str() && !(v == "read" && granted == Some("write")) {
                return Err(GitError::Denied);
            }
        }
        let raw = self
            .raw(
                Method::POST,
                &format!("/app/installations/{}/access_tokens", b.installation.get()),
                jwt,
                Some(json!({"repository_ids":[b.repository.get()],"permissions":permissions})),
            )
            .await?;
        #[derive(serde::Deserialize)]
        struct Reply<'a> {
            token: &'a str,
            expires_at: &'a str,
            permissions: serde_json::Map<String, Value>,
            repositories: Vec<Value>,
        }
        let reply: Reply<'_> = serde_json::from_slice(&raw).map_err(|_| GitError::Integrity)?;
        #[cfg(test)]
        self.trace
            .lock()
            .unwrap()
            .tokens
            .push((Zeroizing::new(reply.token.into()), purpose.into()));
        let expires = parse_time(reply.expires_at)?;
        let hour = now.checked_add(3600).ok_or(GitError::Integrity)?;
        if expires <= now
            || expires > hour.checked_add(CLOCK_SKEW).ok_or(GitError::Integrity)?
            || reply.token.is_empty()
            || reply.token.len() > 16384
            || reply.token.bytes().any(|b| b.is_ascii_control())
            || Value::Object(reply.permissions) != permissions
            || reply.repositories.len() != 1
            || reply.repositories[0]["id"].as_i64() != Some(b.repository.get())
        {
            return Err(GitError::Integrity);
        }
        let location = reply.repositories[0]["full_name"]
            .as_str()
            .ok_or(GitError::Integrity)?
            .to_owned();
        model::location(&location)?;
        let token = Token {
            value: Zeroizing::new(reply.token.into()),
            // The margin never extends how long the controller uses a token.
            expires: expires.min(hour),
            location,
        };
        let meta = self
            .get(&token, &format!("/repositories/{}", b.repository.get()))
            .await?;
        if meta["id"].as_i64() != Some(b.repository.get())
            || meta["full_name"].as_str() != Some(&token.location)
        {
            return Err(GitError::Integrity);
        }
        let actual = self
            .json(
                Method::GET,
                &format!("/repos/{}/installation", token.location),
                jwt,
                None,
            )
            .await?;
        if actual["id"].as_i64() != Some(b.installation.get())
            || actual["app_id"].as_i64() != Some(b.app.get())
        {
            return Err(GitError::Revoked);
        }
        Ok(token)
    }
    pub async fn get(&self, t: &Token, p: &str) -> Result<Value, GitError> {
        self.json(Method::GET, p, &t.value, None).await
    }
    pub async fn post(&self, t: &Token, p: &str, b: Value) -> Result<Value, GitError> {
        self.json(Method::POST, p, &t.value, Some(b)).await
    }
    pub async fn reference(&self, t: &Token, r: &str) -> Result<Option<GitSha>, GitError> {
        let short = r.strip_prefix("refs/").ok_or(GitError::InvalidInput)?;
        match self
            .get(t, &format!("/repos/{}/git/ref/{short}", t.location))
            .await
        {
            Ok(v) => {
                if v["ref"] != r || v["object"]["type"] != "commit" {
                    return Err(GitError::Integrity);
                }
                Ok(Some(sha(&v["object"]["sha"])?))
            }
            Err(GitError::Unavailable) => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub async fn source(
        &self,
        t: &Token,
        b: &RepositoryBinding,
        expected: &GitSha,
    ) -> Result<PinnedSource, GitError> {
        let actual = self
            .reference(t, &format!("refs/heads/{}", b.source_branch))
            .await?
            .ok_or(GitError::Unavailable)?;
        if actual != *expected {
            return Err(GitError::Conflict);
        }
        let c = self
            .get(
                t,
                &format!("/repos/{}/git/commits/{}", t.location, expected.as_str()),
            )
            .await?;
        if sha(&c["sha"])? != *expected {
            return Err(GitError::Integrity);
        }
        let root = sha(&c["tree"]["sha"])?;
        let mut pending = vec![(String::new(), root.clone())];
        let mut files = Vec::new();
        let mut visited = 0usize;
        let mut total = 0usize;
        while let Some((prefix, id)) = pending.pop() {
            visited += 1;
            if visited > 256 {
                return Err(GitError::ResourceLimit);
            }
            let tree = self
                .get(
                    t,
                    &format!("/repos/{}/git/trees/{}", t.location, id.as_str()),
                )
                .await?;
            if sha(&tree["sha"])? != id || tree["truncated"] != false {
                return Err(GitError::Integrity);
            }
            let entries = tree["tree"].as_array().ok_or(GitError::Integrity)?;
            if files.len() + pending.len() + entries.len() > 256 {
                return Err(GitError::ResourceLimit);
            }
            let mut raw_entries = Vec::new();
            let mut names = std::collections::BTreeSet::new();
            for entry in entries {
                let name = entry["path"].as_str().ok_or(GitError::Integrity)?;
                source_path(name)?;
                if name.contains('/') || !names.insert(name.to_owned()) {
                    return Err(GitError::Integrity);
                }
                let full = format!("{prefix}{name}");
                source_path(&full)?;
                let mode = entry["mode"].as_str().ok_or(GitError::Integrity)?;
                let kind = entry["type"].as_str().ok_or(GitError::Integrity)?;
                let id = sha(&entry["sha"])?;
                let sort_name = if kind == "tree" {
                    format!("{name}/")
                } else {
                    name.to_owned()
                };
                raw_entries.push((sort_name, name.to_owned(), mode.to_owned(), id.clone()));
                match (mode, kind) {
                    ("040000", "tree") => pending.push((format!("{full}/"), id)),
                    ("100644", "blob") | ("100755", "blob") => {
                        let blob = self
                            .get(
                                t,
                                &format!("/repos/{}/git/blobs/{}", t.location, id.as_str()),
                            )
                            .await?;
                        if sha(&blob["sha"])? != id || blob["encoding"] != "base64" {
                            return Err(GitError::Integrity);
                        }
                        let content = blob["content"].as_str().ok_or(GitError::Integrity)?;
                        if content.len() > 100000 {
                            return Err(GitError::ResourceLimit);
                        }
                        let bytes = STANDARD
                            .decode(content.replace('\n', ""))
                            .map_err(|_| GitError::Integrity)?;
                        total += bytes.len();
                        if bytes.len() > 65536 || total > 1024 * 1024 {
                            return Err(GitError::ResourceLimit);
                        }
                        if blob["size"].as_u64() != Some(bytes.len() as u64)
                            || model::object("blob", &bytes) != id
                        {
                            return Err(GitError::Integrity);
                        }
                        files.push(SourceFile {
                            path: full,
                            mode: mode.into(),
                            sha: id,
                            bytes,
                        });
                    }
                    _ => return Err(GitError::Unsupported),
                }
            }
            raw_entries.sort_by(|a, b| a.0.cmp(&b.0));
            let mut raw = Vec::new();
            for (_, name, mode, id) in raw_entries {
                raw.extend_from_slice(if mode == "040000" {
                    b"40000"
                } else {
                    mode.as_bytes()
                });
                raw.push(b' ');
                raw.extend_from_slice(name.as_bytes());
                raw.push(0);
                raw.extend_from_slice(&unhex(id.as_str())?);
            }
            if model::object("tree", &raw) != id {
                return Err(GitError::Integrity);
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(PinnedSource {
            repository: b.repository,
            commit: expected.clone(),
            tree: root,
            files,
        })
    }
}
/// `None` accepts the status. `throttled` is the remote's rate-limit signal.
pub(super) fn refused(status: StatusCode, throttled: bool) -> Option<GitError> {
    match status {
        StatusCode::TOO_MANY_REQUESTS => Some(GitError::Throttled),
        StatusCode::FORBIDDEN if throttled => Some(GitError::Throttled),
        StatusCode::NOT_FOUND => Some(GitError::Unavailable),
        StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY => Some(GitError::Conflict),
        s if s.is_server_error() => Some(GitError::UnknownOutcome),
        s if !s.is_success() => Some(GitError::Denied),
        _ => None,
    }
}
pub(super) fn sha(v: &Value) -> Result<GitSha, GitError> {
    GitSha::parse(v.as_str().ok_or(GitError::Integrity)?).map_err(|_| GitError::Integrity)
}
pub(super) fn parse_time(s: &str) -> Result<i64, GitError> {
    aws_smithy_types::DateTime::from_str(s, aws_smithy_types::date_time::Format::DateTime)
        .map(|t| t.secs())
        .map_err(|_| GitError::Integrity)
}
pub(super) fn date(t: i64) -> Result<String, GitError> {
    aws_smithy_types::DateTime::from_secs(t)
        .fmt(aws_smithy_types::date_time::Format::DateTime)
        .map_err(|_| GitError::InvalidInput)
}
pub(super) fn unhex(s: &str) -> Result<Vec<u8>, GitError> {
    if !s.len().is_multiple_of(2) {
        return Err(GitError::InvalidInput);
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| GitError::InvalidInput))
        .collect()
}
fn source_path(s: &str) -> Result<(), GitError> {
    if s.len() > 240
        || s.split('/')
            .any(|c| c.is_empty() || c == "." || c == ".." || c.eq_ignore_ascii_case(".git"))
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_. /".contains(&b))
    {
        return Err(GitError::InvalidInput);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn live_client_has_the_fixed_origin_and_never_sends_over_plain_http() {
        let mut api = Api::live().unwrap();
        assert_eq!(api.origin, "https://api.github.com");
        assert_eq!(api.active(), Ok(()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        api.origin = format!("http://{}", listener.local_addr().unwrap());
        assert_eq!(
            api.raw(Method::GET, "/app", "synthetic", None).await.err(),
            Some(GitError::UnknownOutcome)
        );
        let accepted =
            tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept()).await;
        assert!(accepted.is_err(), "no connection may be opened");
    }
}
