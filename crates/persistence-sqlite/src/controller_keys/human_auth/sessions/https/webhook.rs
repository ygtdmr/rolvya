//! PROD-04 GitHub webhook deliveries: the only route that serves no browser. It exists
//! only while the host configuration names a GitHub App. The signature over the body is the
//! sole authority, and a delivery can only restrict access, never grant or restore it.
use super::*;
use crate::controller_keys::github_app::{GitError, GitHubRemote};
use axum::http::Method;

pub(super) const PATH: &str = "/hooks/github";
/// GitHub sends installation events far below this; larger bodies are refused unread.
const MAX_BODY: usize = 262_144;

impl HumanBrowserServer {
    pub(super) async fn github_webhook(
        &self,
        github: &GitHubRemote,
        r: Request<Body>,
    ) -> Result<Response<Body>, AuthError> {
        let h = r.headers();
        let single = |key: &str| -> Option<&str> {
            let mut all = h.get_all(key).iter();
            let v = all.next()?.to_str().ok()?;
            if all.next().is_some() { None } else { Some(v) }
        };
        if r.method() != Method::POST
            || r.uri().query().is_some()
            || single("content-type").and_then(|v| v.split(';').next()) != Some("application/json")
        {
            return Err(AuthError::InvalidInput);
        }
        // A browser never delivers a webhook, so nothing it adds on its own is accepted.
        if single("host") != self.expected.strip_prefix("https://")
            || h.keys().any(|k| {
                matches!(
                    k.as_str(),
                    "origin" | "cookie" | "authorization" | "forwarded" | "sec-fetch-site"
                ) || k.as_str().starts_with("x-forwarded-")
            })
        {
            return Err(AuthError::Denied);
        }
        let delivery = single("x-github-delivery")
            .ok_or(AuthError::Denied)?
            .to_owned();
        let signature = single("x-hub-signature-256")
            .ok_or(AuthError::Denied)?
            .to_owned();
        let body = axum::body::to_bytes(r.into_body(), MAX_BODY)
            .await
            .map_err(|_| AuthError::InvalidInput)?;
        match github.deliver(&delivery, &signature, &body).await {
            // The outcome stays private: the sender learns only that it was recorded.
            Ok(()) => Ok(json(
                StatusCode::ACCEPTED,
                &serde_json::json!({"schema":1,"state":"received"}),
            )),
            Err(GitError::Denied | GitError::Revoked) => Err(AuthError::Denied),
            Err(GitError::InvalidInput | GitError::ResourceLimit) => Err(AuthError::InvalidInput),
            Err(GitError::Conflict) => Err(AuthError::Conflict),
            Err(_) => Err(AuthError::Unavailable),
        }
    }
}
