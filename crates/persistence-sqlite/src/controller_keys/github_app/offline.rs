//! RC-04 offline-validation GitHub simulator. Compiled only with the
//! `offline-validation` feature. It answers the publisher's REST requests in
//! process; there is no socket. App JWTs, scoped installation tokens, object
//! identities and ref rules are checked as the remote would check them.
//!
//! State is in memory: a controller restart loses simulated refs, and the real
//! publication journal must treat that as an unknown or missing remote effect.
use super::{http, model, *};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use reqwest::{Method, StatusCode};
use rolvya_domain::ids::ProjectId;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard},
};

pub(in crate::controller_keys) const CONNECTION: &str = "offline-github";
pub(in crate::controller_keys) const ACCOUNT: &str = "offline-github";
pub(in crate::controller_keys) const SIGNING_RECORD: &str = "offline-github-app";
pub(in crate::controller_keys) const WEBHOOK_RECORD: &str = "offline-github-webhook";
const APP: i64 = 1;
const INSTALLATION: i64 = 1;
const BRANCH: &str = "main";
const EPOCH: i64 = 1_700_000_000;
const TOKEN_SECONDS: i64 = 600;
/// Initial repository content. Untrusted data, like any remote source.
pub const FILES: [(&str, &str); 3] = [
    ("src/alpha.txt", "alpha=1\n"),
    ("src/beta.txt", "beta=2\n"),
    ("src/shared.txt", "shared=3\n"),
];

fn repository(p: &ProjectId) -> Result<(RepositoryId, String), GitError> {
    let h = hash(format!("rolvya/offline-github/v1\0{}", p.as_str()).as_bytes());
    // 48 bits: positive and exact in JSON numbers.
    let id = i64::from_str_radix(&h[..12], 16).map_err(|_| GitError::Integrity)?;
    Ok((
        RepositoryId::new(id.max(1))?,
        format!("offline-rolvya/{}", &h[..24]),
    ))
}
/// The exact binding an Owner may consent to. It references Broker records and
/// carries no secret.
pub(in crate::controller_keys) fn binding(
    p: &ProjectId,
    signing_version: u64,
    webhook_version: u64,
    valid_until: i64,
) -> Result<RepositoryBinding, GitError> {
    let (repository, location) = repository(p)?;
    let reference = |record: &str, version| CredentialReference {
        connection: CONNECTION.into(),
        account: ACCOUNT.into(),
        record: record.into(),
        version,
    };
    let b = RepositoryBinding {
        project: p.clone(),
        app: AppId::new(APP)?,
        installation: InstallationId::new(INSTALLATION)?,
        repository,
        location,
        source_branch: BRANCH.into(),
        permissions: InstallationPermissions {
            contents: Permission::Write,
            metadata: Permission::Read,
            pull_requests: Permission::Write,
        },
        namespace: IsolatedNamespace::RolvyaAttemptsV1,
        allowed_prefixes: vec!["src/".into()],
        signing_key: reference(SIGNING_RECORD, signing_version),
        webhook_secret: reference(WEBHOOK_RECORD, webhook_version),
        expected_version: 0,
        valid_until,
        enabled: true,
    };
    b.validate()?;
    Ok(b)
}
/// Broker record body for the simulated App key. Rejects anything that is not an
/// RSA key of at least 2048 bits.
pub(in crate::controller_keys) fn signing_record(
    encoded: &str,
) -> Result<zeroize::Zeroizing<String>, GitError> {
    let pkcs8 = STANDARD
        .decode(encoded)
        .map(zeroize::Zeroizing::new)
        .map_err(|_| GitError::InvalidInput)?;
    let pair =
        ring::signature::RsaKeyPair::from_pkcs8(&pkcs8).map_err(|_| GitError::InvalidInput)?;
    if pair.public().modulus_len() < 256 {
        return Err(GitError::InvalidInput);
    }
    Ok(zeroize::Zeroizing::new(format!(
        "{{\"format\":1,\"app_id\":{APP},\"pkcs8\":\"{encoded}\"}}"
    )))
}

struct Object {
    kind: &'static str,
    body: Value,
}
struct Grant {
    repository: i64,
    permissions: Value,
    expires: i64,
}
struct Repository {
    id: i64,
    public_key: Vec<u8>,
    objects: BTreeMap<String, Object>,
    refs: BTreeMap<String, String>,
    pulls: Vec<Value>,
}
#[derive(Default)]
struct State {
    repositories: BTreeMap<String, Repository>,
    tokens: BTreeMap<String, Grant>,
}
#[derive(Default)]
pub struct OfflineGitHub(Mutex<State>);
type Reply = Result<Value, StatusCode>;
const NOT_FOUND: StatusCode = StatusCode::NOT_FOUND;
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const INVALID: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;

impl Repository {
    fn new(id: i64, public_key: Vec<u8>) -> Result<Self, GitError> {
        let mut r = Self {
            id,
            public_key,
            objects: BTreeMap::new(),
            refs: BTreeMap::new(),
            pulls: Vec::new(),
        };
        let files: Vec<_> = FILES
            .iter()
            .map(|(path, text)| SourceFile {
                path: (*path).into(),
                mode: "100644".into(),
                sha: model::object("blob", text.as_bytes()),
                bytes: text.as_bytes().to_vec(),
            })
            .collect();
        for f in &files {
            r.blob(&f.bytes);
        }
        let (root, all) = publication::source_trees(&files)?;
        for (sha, entries) in all {
            r.objects.insert(
                sha.as_str().into(),
                Object {
                    kind: "tree",
                    body: json!({"sha":sha,"tree":entries,"truncated":false}),
                },
            );
        }
        let message = "Offline validation source\n";
        let text = format!(
            "tree {}\nauthor Offline <offline@invalid> {EPOCH} +0000\ncommitter Offline <offline@invalid> {EPOCH} +0000\n\n{message}",
            root.as_str()
        );
        let sha = model::object("commit", text.as_bytes());
        r.objects.insert(
            sha.as_str().into(),
            Object {
                kind: "commit",
                body: json!({"sha":sha,"tree":{"sha":root},"parents":[],"message":message}),
            },
        );
        r.refs
            .insert(format!("refs/heads/{BRANCH}"), sha.as_str().into());
        Ok(r)
    }
    fn blob(&mut self, bytes: &[u8]) -> GitSha {
        let sha = model::object("blob", bytes);
        self.objects.insert(
            sha.as_str().into(),
            Object {
                kind: "blob",
                body: json!({"sha":sha,"size":bytes.len(),"encoding":"base64","content":STANDARD.encode(bytes)}),
            },
        );
        sha
    }
    fn has(&self, kind: &str, sha: &str) -> bool {
        self.objects.get(sha).is_some_and(|o| o.kind == kind)
    }
    fn read(&self, path: &str) -> Reply {
        if let Some(short) = path.strip_prefix("/git/ref/") {
            let name = format!("refs/{short}");
            let sha = self.refs.get(&name).ok_or(NOT_FOUND)?;
            return Ok(json!({"ref":name,"object":{"type":"commit","sha":sha}}));
        }
        for (prefix, kind) in [
            ("/git/commits/", "commit"),
            ("/git/trees/", "tree"),
            ("/git/blobs/", "blob"),
        ] {
            if let Some(id) = path.strip_prefix(prefix) {
                let object = self.objects.get(id).filter(|o| o.kind == kind);
                return object.map(|o| o.body.clone()).ok_or(NOT_FOUND);
            }
        }
        Err(NOT_FOUND)
    }
    fn write(&mut self, path: &str, b: &Value) -> Reply {
        match path {
            "/git/blobs" => {
                let bytes = b["content"]
                    .as_str()
                    .filter(|_| b["encoding"] == "base64")
                    .and_then(|s| STANDARD.decode(s).ok())
                    .ok_or(INVALID)?;
                Ok(json!({"sha":self.blob(&bytes)}))
            }
            "/git/trees" => {
                let entries = b["tree"].as_array().ok_or(INVALID)?;
                let mut raw = Vec::new();
                for e in entries {
                    let text = |k: &str| e[k].as_str().ok_or(INVALID);
                    let (mode, kind, sha) = (text("mode")?, text("type")?, text("sha")?);
                    if !matches!(
                        (mode, kind),
                        ("040000", "tree") | ("100644" | "100755", "blob")
                    ) || !self.has(kind, sha)
                    {
                        return Err(INVALID);
                    }
                    raw.extend_from_slice(mode.trim_start_matches('0').as_bytes());
                    raw.push(b' ');
                    raw.extend_from_slice(text("path")?.as_bytes());
                    raw.push(0);
                    raw.extend_from_slice(&http::unhex(sha).map_err(|_| INVALID)?);
                }
                let sha = model::object("tree", &raw);
                self.objects.insert(
                    sha.as_str().into(),
                    Object {
                        kind: "tree",
                        body: json!({"sha":sha,"tree":entries,"truncated":false}),
                    },
                );
                Ok(json!({"sha":sha}))
            }
            "/git/commits" => {
                let text = |v: &Value| v.as_str().map(str::to_owned).ok_or(INVALID);
                let (tree, message) = (text(&b["tree"])?, text(&b["message"])?);
                let parents = b["parents"].as_array().ok_or(INVALID)?;
                if !self.has("tree", &tree) || parents.len() != 1 {
                    return Err(INVALID);
                }
                let parent = text(&parents[0])?;
                if !self.has("commit", &parent) {
                    return Err(INVALID);
                }
                let person = |who: &Value| -> Result<String, StatusCode> {
                    Ok(format!(
                        "{} <{}> {} +0000",
                        text(&who["name"])?,
                        text(&who["email"])?,
                        http::parse_time(&text(&who["date"])?).map_err(|_| INVALID)?
                    ))
                };
                let raw = format!(
                    "tree {tree}\nparent {parent}\nauthor {}\ncommitter {}\n\n{message}",
                    person(&b["author"])?,
                    person(&b["committer"])?
                );
                let sha = model::object("commit", raw.as_bytes());
                self.objects.insert(
                    sha.as_str().into(),
                    Object {
                        kind: "commit",
                        body: json!({"sha":sha,"tree":{"sha":tree},"parents":[{"sha":parent}],"message":message}),
                    },
                );
                Ok(json!({"sha":sha}))
            }
            "/git/refs" => {
                let name = b["ref"].as_str().ok_or(INVALID)?;
                let sha = b["sha"].as_str().ok_or(INVALID)?;
                // Protected refs: only new refs in the isolated namespace.
                if !name.starts_with("refs/heads/rolvya/")
                    || !self.has("commit", sha)
                    || self.refs.contains_key(name)
                {
                    return Err(INVALID);
                }
                self.refs.insert(name.into(), sha.into());
                Ok(json!({"ref":name,"object":{"type":"commit","sha":sha}}))
            }
            _ => Err(NOT_FOUND),
        }
    }
    fn pulls(&self, query: &str) -> Value {
        let filter: BTreeMap<_, _> = url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let matches = self.pulls.iter().filter(|v| {
            filter.get("head").is_none_or(|h| {
                h.split_once(':')
                    .is_some_and(|(_, branch)| v["head"]["ref"] == branch)
            }) && filter.get("base").is_none_or(|b| v["base"]["ref"] == *b)
        });
        Value::Array(matches.cloned().collect())
    }
    fn open_pull(&mut self, b: &Value) -> Reply {
        let head = b["head"].as_str().ok_or(INVALID)?;
        let sha = self
            .refs
            .get(&format!("refs/heads/{head}"))
            .ok_or(INVALID)?;
        if b["base"] != BRANCH || b["draft"] != true || b["maintainer_can_modify"] != false {
            return Err(INVALID);
        }
        let pull = json!({"number":self.pulls.len()+1,"head":{"ref":head,"sha":sha,"repo":{"id":self.id}},"base":{"ref":BRANCH,"repo":{"id":self.id}},"merged_at":null});
        self.pulls.push(pull.clone());
        Ok(pull)
    }
}
fn permissions() -> Value {
    json!({"contents":"write","metadata":"read","pull_requests":"write"})
}
impl OfflineGitHub {
    fn state(&self) -> MutexGuard<'_, State> {
        // A panic under the lock leaves plain maps; the journal stays authority.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Registers what the App owner would have set up at GitHub: the repository
    /// and the App's public key. Existing refs survive; a new key replaces.
    fn register(&self, location: &str, id: i64, public_key: Vec<u8>) -> Result<(), GitError> {
        let mut s = self.state();
        if let Some(r) = s.repositories.get_mut(location) {
            r.public_key = public_key;
        } else {
            let r = Repository::new(id, public_key)?;
            s.repositories.insert(location.into(), r);
        }
        Ok(())
    }
    /// Current head of the simulated repository's source branch.
    pub fn head(&self, p: &ProjectId) -> Option<GitSha> {
        let (_, location) = repository(p).ok()?;
        let s = self.state();
        let sha = s
            .repositories
            .get(&location)?
            .refs
            .get(&format!("refs/heads/{BRANCH}"))?;
        GitSha::parse(sha.as_str()).ok()
    }
    /// The simulated repository's source, as a planner would read it.
    pub(crate) fn source(&self, p: &ProjectId) -> Option<(PinnedSource, String)> {
        let (id, location) = repository(p).ok()?;
        let commit = self.head(p)?;
        let s = self.state();
        let object = s
            .repositories
            .get(&location)?
            .objects
            .get(commit.as_str())?;
        let tree = GitSha::parse(object.body["tree"]["sha"].as_str()?).ok()?;
        let files = FILES
            .iter()
            .map(|(path, text)| SourceFile {
                path: (*path).into(),
                mode: "100644".into(),
                sha: model::object("blob", text.as_bytes()),
                bytes: text.as_bytes().to_vec(),
            })
            .collect();
        Some((
            PinnedSource {
                repository: id,
                commit,
                tree,
                files,
            },
            location,
        ))
    }
    /// App JWT: known App, valid signature and times. One App serves every
    /// simulated repository, so the signing key selects what it may see.
    fn app(s: &State, jwt: &str, now: i64) -> Result<Vec<String>, StatusCode> {
        let parts: Vec<_> = jwt.split('.').collect();
        let [header, claims, signature] = parts[..] else {
            return Err(FORBIDDEN);
        };
        let decode = |v: &str| URL_SAFE_NO_PAD.decode(v).map_err(|_| FORBIDDEN);
        let value: Value = serde_json::from_slice(&decode(claims)?).map_err(|_| FORBIDDEN)?;
        let kind: Value = serde_json::from_slice(&decode(header)?).map_err(|_| FORBIDDEN)?;
        let (Some(iat), Some(exp)) = (value["iat"].as_i64(), value["exp"].as_i64()) else {
            return Err(FORBIDDEN);
        };
        if kind["alg"] != "RS256"
            || value["iss"].as_str() != Some(APP.to_string().as_str())
            || iat > now
            || exp <= now
            || exp.saturating_sub(iat) > 600
        {
            return Err(FORBIDDEN);
        }
        let signature = decode(signature)?;
        let signed = format!("{header}.{claims}");
        let visible: Vec<_> = s
            .repositories
            .iter()
            .filter(|(_, r)| {
                ring::signature::UnparsedPublicKey::new(
                    &ring::signature::RSA_PKCS1_2048_8192_SHA256,
                    &r.public_key,
                )
                .verify(signed.as_bytes(), &signature)
                .is_ok()
            })
            .map(|(location, _)| location.clone())
            .collect();
        if visible.is_empty() {
            return Err(FORBIDDEN);
        }
        Ok(visible)
    }
    fn answer(&self, method: &Method, path: &str, bearer: &str, b: &Value, now: i64) -> Reply {
        let mut s = self.state();
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let get = method == Method::GET;
        let installation =
            json!({"id":INSTALLATION,"app_id":APP,"suspended_at":null,"permissions":permissions()});
        if path.starts_with("/app/") || path.ends_with("/installation") {
            let visible = Self::app(&s, bearer, now)?;
            if get && path == format!("/app/installations/{INSTALLATION}") {
                return Ok(installation);
            }
            if get
                && let Some(location) = path
                    .strip_prefix("/repos/")
                    .and_then(|p| p.strip_suffix("/installation"))
            {
                return if visible.iter().any(|v| v == location) {
                    Ok(installation)
                } else {
                    Err(NOT_FOUND)
                };
            }
            if method == Method::POST
                && path == format!("/app/installations/{INSTALLATION}/access_tokens")
            {
                let wanted = b["repository_ids"].as_array().ok_or(INVALID)?;
                let found = s.repositories.iter().find(|(location, r)| {
                    visible.contains(*location) && *wanted == vec![json!(r.id)]
                });
                let (location, id) = found.map(|(l, r)| (l.clone(), r.id)).ok_or(INVALID)?;
                let granted = b["permissions"].as_object().ok_or(INVALID)?;
                let maximum = permissions();
                if granted.is_empty()
                    || granted
                        .iter()
                        .any(|(k, v)| maximum[k] != *v && !(maximum[k] == "write" && v == "read"))
                {
                    return Err(INVALID);
                }
                let mut random = [0u8; 16];
                getrandom::fill(&mut random).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
                let token = format!("offline-installation-{}", hex(&random));
                s.tokens.retain(|_, g| g.expires > now);
                s.tokens.insert(
                    token.clone(),
                    Grant {
                        repository: id,
                        permissions: b["permissions"].clone(),
                        expires: now + TOKEN_SECONDS,
                    },
                );
                let expires = http::date(now + TOKEN_SECONDS).map_err(|_| INVALID)?;
                return Ok(
                    json!({"token":token,"expires_at":expires,"permissions":b["permissions"],"repositories":[{"id":id,"full_name":location}]}),
                );
            }
            return Err(NOT_FOUND);
        }
        let State {
            repositories,
            tokens,
        } = &mut *s;
        let grant = tokens
            .get(bearer)
            .filter(|g| g.expires > now)
            .ok_or(FORBIDDEN)?;
        let (location, r) = repositories
            .iter_mut()
            .find(|(_, r)| r.id == grant.repository)
            .ok_or(NOT_FOUND)?;
        if get && path == format!("/repositories/{}", r.id) {
            return Ok(json!({"id":r.id,"full_name":location}));
        }
        // A token sees only its own repository.
        let path = path
            .strip_prefix("/repos/")
            .and_then(|p| p.strip_prefix(location.as_str()))
            .ok_or(NOT_FOUND)?;
        let may = |name: &str| grant.permissions[name] == "write";
        match (path, get, method == Method::POST) {
            ("/pulls", true, _) if !grant.permissions["pull_requests"].is_null() => {
                Ok(r.pulls(query))
            }
            ("/pulls", _, true) if may("pull_requests") => r.open_pull(b),
            ("/pulls", _, _) => Err(FORBIDDEN),
            (_, true, _) if !grant.permissions["contents"].is_null() => r.read(path),
            (_, _, true) if may("contents") => r.write(path, b),
            _ => Err(FORBIDDEN),
        }
    }
    /// The status mapping is the production one ([`http::refused`]).
    pub(super) fn raw(
        &self,
        method: &Method,
        path: &str,
        bearer: &str,
        body: Option<&Value>,
    ) -> Result<zeroize::Zeroizing<Vec<u8>>, GitError> {
        let now = SystemClock.now().map_err(|_| GitError::Unavailable)?;
        match self.answer(method, path, bearer, body.unwrap_or(&Value::Null), now) {
            Ok(v) => Ok(zeroize::Zeroizing::new(v.to_string().into_bytes())),
            Err(status) => Err(http::refused(status, false).unwrap_or(GitError::Integrity)),
        }
    }
}
impl GitHubRemote {
    /// The real publisher over the in-process simulator.
    pub async fn open_offline(
        b: &ControllerBootstrap,
        world: Arc<OfflineGitHub>,
    ) -> Result<Self, GitError> {
        let mut remote = Self::open(b).await?;
        remote.http = http::Api::offline(world);
        Ok(remote)
    }
    /// Registers the project's currently consented binding with the simulator.
    /// Only the exact offline binding is accepted.
    pub async fn offline_register(&self, p: &ProjectId) -> Result<(), GitError> {
        let world = self.http.world().ok_or(GitError::LiveIntegrationDisabled)?;
        let mut tx = self.store.pool.begin().await?;
        let c = consent::current(&mut tx, &self.key, p, self.now()?).await?;
        let expected = binding(
            p,
            c.binding.signing_key.version,
            c.binding.webhook_secret.version,
            c.binding.valid_until,
        )?;
        let expected = RepositoryBinding {
            expected_version: c.binding.expected_version,
            ..expected
        };
        if c.binding != expected {
            return Err(GitError::Denied);
        }
        let public = super::super::secret_broker::github_consumer::offline_public_key(
            &mut tx, &self.key, &c,
        )
        .await?;
        tx.commit().await?;
        world.register(&c.binding.location, c.binding.repository.get(), public)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::KeyPair;
    const T: i64 = 1_800_000_000;
    fn pair() -> (ring::signature::RsaKeyPair, Vec<u8>) {
        let (pkcs8, public) = super::super::tests::signing_key_fixture();
        let pair = ring::signature::RsaKeyPair::from_pkcs8(&pkcs8).unwrap();
        assert_eq!(pair.public_key().as_ref(), public);
        (pair, public)
    }
    fn jwt(pair: &ring::signature::RsaKeyPair, iss: &str, iat: i64, exp: i64) -> String {
        let part = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let input = format!(
            "{}.{}",
            part(json!({"alg":"RS256","typ":"JWT"})),
            part(json!({"iat":iat,"exp":exp,"iss":iss}))
        );
        let mut s = vec![0; pair.public().modulus_len()];
        pair.sign(
            &ring::signature::RSA_PKCS1_SHA256,
            &ring::rand::SystemRandom::new(),
            input.as_bytes(),
            &mut s,
        )
        .unwrap();
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(s))
    }
    fn world(public: &[u8]) -> (OfflineGitHub, i64, String) {
        let w = OfflineGitHub::default();
        let (id, location) = repository(&ProjectId::new("project-o").unwrap()).unwrap();
        w.register(&location, id.get(), public.to_vec()).unwrap();
        (w, id.get(), location)
    }
    fn token(w: &OfflineGitHub, j: &str, id: i64, permissions: Value) -> Reply {
        w.answer(
            &Method::POST,
            "/app/installations/1/access_tokens",
            j,
            &json!({"repository_ids":[id],"permissions":permissions}),
            T,
        )
    }
    #[test]
    fn only_a_current_jwt_of_the_registered_key_reaches_its_repository() {
        let (pair, public) = pair();
        let (w, id, _) = world(&public);
        let good = jwt(&pair, "1", T - 60, T + 540);
        let path = "/app/installations/1";
        assert!(w.answer(&Method::GET, path, &good, &Value::Null, T).is_ok());
        let (head, signature) = good.rsplit_once('.').unwrap();
        let mut bad = URL_SAFE_NO_PAD.decode(signature).unwrap();
        bad[0] ^= 1;
        for j in [
            format!("{head}.{}", URL_SAFE_NO_PAD.encode(bad)),
            jwt(&pair, "2", T - 60, T + 540),
            jwt(&pair, "1", T - 700, T - 100),
            jwt(&pair, "1", T + 60, T + 540),
            jwt(&pair, "1", T - 60, T + 600),
            "offline".into(),
        ] {
            assert_eq!(
                w.answer(&Method::GET, path, &j, &Value::Null, T),
                Err(FORBIDDEN)
            );
        }
        let read = json!({"contents":"read","metadata":"read"});
        assert!(token(&w, &good, id, read.clone()).is_ok());
        // Another repository, a broader grant, and an empty grant.
        assert_eq!(token(&w, &good, id + 1, read), Err(INVALID));
        assert_eq!(
            token(&w, &good, id, json!({"administration":"write"})),
            Err(INVALID)
        );
        assert_eq!(
            token(&w, &good, id, json!({"metadata":"write"})),
            Err(INVALID)
        );
        assert_eq!(token(&w, &good, id, json!({})), Err(INVALID));
    }
    #[test]
    fn tokens_are_scoped_expire_and_cannot_touch_protected_refs() {
        let (pair, public) = pair();
        let (w, id, location) = world(&public);
        let other = repository(&ProjectId::new("project-p").unwrap()).unwrap();
        w.register(&other.1, other.0.get(), public).unwrap();
        let j = jwt(&pair, "1", T - 60, T + 540);
        let text = |v: Reply| v.unwrap()["token"].as_str().unwrap().to_owned();
        let reader = text(token(&w, &j, id, json!({"contents":"read"})));
        let writer = text(token(&w, &j, id, json!({"contents":"write"})));
        let call = |m: Method, t: &str, path: &str, b: Value, now: i64| {
            w.answer(&m, &format!("/repos/{path}"), t, &b, now)
        };
        let main = format!("{location}/git/ref/heads/main");
        let base = call(Method::GET, &reader, &main, Value::Null, T).unwrap()["object"]["sha"]
            .as_str()
            .unwrap()
            .to_owned();
        // Expired, unknown, and other-repository access.
        assert_eq!(
            call(Method::GET, &reader, &main, Value::Null, T + TOKEN_SECONDS),
            Err(FORBIDDEN)
        );
        assert_eq!(
            call(Method::GET, "offline-x", &main, Value::Null, T),
            Err(FORBIDDEN)
        );
        assert_eq!(
            call(
                Method::GET,
                &reader,
                &format!("{}/git/ref/heads/main", other.1),
                Value::Null,
                T
            ),
            Err(NOT_FOUND)
        );
        let refs = format!("{location}/git/refs");
        let create = |name: &str, sha: &str| json!({"ref":name,"sha":sha});
        let good = create("refs/heads/rolvya/a", &base);
        assert_eq!(
            call(Method::POST, &reader, &refs, good.clone(), T),
            Err(FORBIDDEN)
        );
        for (name, sha) in [
            ("refs/heads/main", base.as_str()),
            ("refs/heads/other", base.as_str()),
            ("refs/heads/rolvya/a", &"0".repeat(40)),
        ] {
            assert_eq!(
                call(Method::POST, &writer, &refs, create(name, sha), T),
                Err(INVALID),
                "{name}"
            );
        }
        assert!(call(Method::POST, &writer, &refs, good.clone(), T).is_ok());
        // Refs are never moved.
        assert_eq!(call(Method::POST, &writer, &refs, good, T), Err(INVALID));
        // Contents-only tokens cannot open pull requests.
        assert_eq!(
            call(
                Method::POST,
                &writer,
                &format!("{location}/pulls"),
                json!({"head":"rolvya/a","base":"main","draft":true,"maintainer_can_modify":false}),
                T
            ),
            Err(FORBIDDEN)
        );
    }
}
