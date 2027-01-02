use super::*;
mod driver;
mod model;
mod security;
mod webhook;
#[test]
fn canonical_origin_and_request_facts_do_not_accept_forwarding_or_cross_origin() {
    for bad in [
        "http://localhost",
        "https://host.test/",
        "https://host.test/path",
        "https://person@host.test",
        "https://host.test?x=1",
    ] {
        assert!(origin(bad).is_err(), "{bad}");
    }
    assert!(origin("https://host.test").is_ok());
    let r = || {
        Request::builder()
            .uri("/api/control/v1/auth/context")
            .header("host", "host.test")
            .header("sec-fetch-site", "same-origin")
            .body(Body::empty())
            .unwrap()
    };
    assert!(check_headers(&r(), "https://host.test").is_ok());
    let mut wrong = r();
    wrong.headers_mut().insert(
        "x-forwarded-proto",
        header::HeaderValue::from_static("https"),
    );
    assert!(check_headers(&wrong, "https://host.test").is_err());
    let wrong = Request::builder()
        .method("POST")
        .uri("/api/control/v1/auth/password")
        .header("host", "host.test")
        .header("sec-fetch-site", "same-origin")
        .header("origin", "https://evil.test")
        .body(Body::empty())
        .unwrap();
    assert!(check_headers(&wrong, "https://host.test").is_err());
}

use crate::controller_keys::human_auth::sessions::owner::tests::panel::{
    BrowserSeed, browser_seed,
};
use crate::controller_keys::provider_accounts::{ModelAccess, ProviderRegistry};
use crate::controller_keys::worker_auth::https::tls::ServerIdentity;
use rustls::pki_types::PrivatePkcs8KeyDer;
use std::{sync::atomic::Ordering, time::Duration};
struct Running {
    server: Arc<HumanBrowserServer>,
    seed: SeedRemainder,
    http: reqwest::Client,
    base: String,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<Result<(), AuthError>>,
}
struct SeedRemainder {
    _root: tempfile::TempDir,
    store: PlanStore,
    clock: Arc<std::sync::atomic::AtomicI64>,
    mail: super::super::owner::tests::panel::MailProbe,
    user: HumanId,
    email: EmailAddress,
    credential: Password,
    viewer_email: EmailAddress,
    viewer_credential: Password,
    project: crate::ProjectId,
    fingerprint: String,
    totp: Option<Zeroizing<Vec<u8>>>,
    recovery: Vec<Zeroizing<String>>,
}
#[derive(Clone)]
struct Browser {
    http: reqwest::Client,
    base: String,
    cookies: BTreeMap<String, String>,
    /// Headers a reverse proxy adds.
    forwarded: Vec<(&'static str, String)>,
}
impl Browser {
    fn new(r: &Running) -> Self {
        Self {
            http: r.http.clone(),
            base: r.base.clone(),
            cookies: BTreeMap::new(),
            forwarded: Vec::new(),
        }
    }
    async fn raw(
        &mut self,
        method: reqwest::Method,
        path: &str,
        body: Option<serde_json::Value>,
        csrf: Option<&str>,
    ) -> reqwest::Response {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .header("sec-fetch-site", "same-origin")
            .header("origin", &self.base);
        for (name, value) in &self.forwarded {
            req = req.header(*name, value);
        }
        if !self.cookies.is_empty() {
            req = req.header(
                "cookie",
                self.cookies
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        }
        if let Some(csrf) = csrf {
            req = req.header("x-rolvya-csrf", csrf)
        }
        if let Some(body) = body {
            req = req
                .header("content-type", "application/json")
                .body(serde_json::to_vec(&body).unwrap())
        }
        let response = req.send().await.unwrap();
        for c in response.headers().get_all("set-cookie") {
            let (name, value) = c
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .split_once('=')
                .unwrap();
            if value.is_empty() {
                self.cookies.remove(name);
            } else {
                self.cookies.insert(name.to_owned(), value.to_owned());
            }
        }
        response
    }
    async fn call(
        &mut self,
        method: reqwest::Method,
        path: &str,
        body: Option<serde_json::Value>,
        csrf: Option<&str>,
    ) -> (u16, serde_json::Value) {
        let r = self.raw(method, path, body, csrf).await;
        let status = r.status().as_u16();
        let bytes = r.bytes().await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }
    async fn initialize(&mut self) -> String {
        let (status, v) = self
            .call(
                reqwest::Method::GET,
                "/api/control/v1/auth/context",
                None,
                None,
            )
            .await;
        assert_eq!(status, 200);
        v["csrf"].as_str().unwrap().to_owned()
    }
    async fn login(&mut self, r: &Running, viewer: bool) -> (u16, serde_json::Value) {
        let csrf = self.initialize().await;
        let (email, credential) = if viewer {
            (&r.seed.viewer_email, &r.seed.viewer_credential)
        } else {
            (&r.seed.email, &r.seed.credential)
        };
        self.call(reqwest::Method::POST,"/api/control/v1/auth/password",Some(serde_json::json!({"email":email.as_str(),"password":std::str::from_utf8(&credential.0).unwrap()})),Some(&csrf)).await
    }
    async fn session(&mut self) -> (u16, serde_json::Value) {
        self.call(
            reqwest::Method::GET,
            "/api/control/v1/auth/session",
            None,
            None,
        )
        .await
    }
}
async fn fixture_assets(root: &std::path::Path) -> BrowserAssets {
    let path = root.join("assets");
    write_shell(&path).await;
    BrowserAssets::load(&path).await.unwrap()
}
async fn write_shell(path: &std::path::Path) {
    write_shell_with(path, STRICT_CSP, true).await;
}
const STRICT_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; style-src-attr 'none'; img-src 'self'; font-src 'self'; connect-src 'self'; worker-src 'self'; manifest-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'";
async fn write_shell_with(path: &std::path::Path, csp: &str, css_integrity: bool) {
    tokio::fs::create_dir(path).await.unwrap();
    for (name, bytes) in super::assets::fixture_shell(csp, css_integrity) {
        tokio::fs::write(path.join(name), bytes).await.unwrap()
    }
}
#[tokio::test]
async fn distribution_serves_chunks_css_and_fonts() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("web");
    write_shell(&path).await;
    tokio::fs::write(path.join("chunk-Ab_9-xyz.js"), "void 0;")
        .await
        .unwrap();
    tokio::fs::write(path.join("font-abcdefgh.woff2"), b"wOF2")
        .await
        .unwrap();
    let assets = BrowserAssets::load(&path).await.unwrap();
    for (file, mime) in [
        (
            "/chunk-Ab_9-xyz.js",
            "application/javascript; charset=utf-8",
        ),
        ("/app.abcdefgh.css", "text/css; charset=utf-8"),
        ("/font-abcdefgh.woff2", "font/woff2"),
    ] {
        let r = assets.response(file).unwrap();
        assert_eq!(r.headers()[header::CONTENT_TYPE], mime, "{file}");
        assert_eq!(
            r.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable",
            "{file}"
        );
    }
}
#[tokio::test]
async fn distribution_requires_one_stylesheet_with_integrity() {
    let root = tempfile::tempdir().unwrap();
    let none = root.path().join("none");
    write_shell(&none).await;
    tokio::fs::remove_file(none.join("app.abcdefgh.css"))
        .await
        .unwrap();
    assert!(BrowserAssets::load(&none).await.is_err(), "no stylesheet");
    let two = root.path().join("two");
    write_shell(&two).await;
    tokio::fs::write(two.join("app.zzzzzzzz.css"), "a{}")
        .await
        .unwrap();
    assert!(BrowserAssets::load(&two).await.is_err(), "two stylesheets");
    let wrong = root.path().join("wrong");
    write_shell_with(&wrong, STRICT_CSP, false).await;
    assert!(BrowserAssets::load(&wrong).await.is_err(), "bad integrity");
}
#[tokio::test]
async fn distribution_rejects_weak_style_policy() {
    let root = tempfile::tempdir().unwrap();
    for (n, csp) in [
        STRICT_CSP.replace("style-src 'self'; ", ""),
        STRICT_CSP.replace("style-src 'self'", "style-src 'self' 'unsafe-inline'"),
        STRICT_CSP.replace("font-src 'self'; ", ""),
    ]
    .iter()
    .enumerate()
    {
        let dir = root.path().join(format!("weak-{n}"));
        write_shell_with(&dir, csp, true).await;
        assert!(BrowserAssets::load(&dir).await.is_err(), "{csp}");
    }
}
#[tokio::test]
async fn spa_fallback_serves_shell_for_route_paths() {
    let root = tempfile::tempdir().unwrap();
    let assets = fixture_assets(root.path()).await;
    let shell = axum::body::to_bytes(assets.response("/").unwrap().into_body(), usize::MAX)
        .await
        .unwrap();
    for path in [
        "/p/prj_atlas/execution",
        "/account/security",
        "/settings/workspace",
    ] {
        let r = assets.response(path).expect(path);
        assert_eq!(
            r.headers()[header::CACHE_CONTROL],
            "public, max-age=0, must-revalidate"
        );
        assert!(r.headers().contains_key(header::CONTENT_SECURITY_POLICY));
        let body = axum::body::to_bytes(r.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body, shell, "{path}");
    }
}
#[test]
fn only_shell_routes_take_a_short_view_query() {
    use super::assets::shell_query;
    for (path, query) in [
        ("/p/prj_atlas/execution", "task=task-a"),
        ("/p/prj_atlas/projects", "tab=plan&task=G2-2"),
        ("/", "next=%2Fp%2Fx"),
    ] {
        assert!(shell_query(path, query), "{path}?{query}");
    }
    let long = "a".repeat(513);
    for (path, query) in [
        ("/app.0123456789ab.js", "v=1"),
        ("/locale-tr.0123456789ab.json", "v=1"),
        ("/health/live", "x=1"),
        ("/health/ready", "x=1"),
        ("/api/control/v1/projects", "x=1"),
        ("/p/prj_atlas/execution", ""),
        ("/p/prj_atlas/execution", long.as_str()),
        ("/p/prj_atlas/execution", "task=<script>"),
        ("/p/prj_atlas/execution", "task=a b"),
        ("/a//b", "x=1"),
    ] {
        assert!(!shell_query(path, query), "{path}?{query}");
    }
}
#[tokio::test]
async fn spa_fallback_never_masks_files_or_api() {
    let root = tempfile::tempdir().unwrap();
    let assets = fixture_assets(root.path()).await;
    let long = format!("/{}", "a".repeat(300));
    for path in [
        "/missing.js",
        "/chunk-zzz.js",
        "/api/control/v1/x",
        "/api",
        "/a/../b",
        "/%2e%2e/x",
        "/a//b",
        long.as_str(),
    ] {
        assert!(assets.response(path).is_none(), "{path}");
    }
}
#[tokio::test]
async fn distribution_serves_brand_images_and_catalogs_and_rejects_anything_else() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("web");
    write_shell(&path).await;
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    tokio::fs::write(path.join("rolvya-mark.abcdefgh.svg"), svg)
        .await
        .unwrap();
    tokio::fs::write(path.join("locale-tr.0123456789ab.json"), "{}")
        .await
        .unwrap();
    let assets = BrowserAssets::load(&path).await.unwrap();
    for (file, mime) in [
        ("/rolvya-mark.abcdefgh.svg", "image/svg+xml"),
        (
            "/locale-tr.0123456789ab.json",
            "application/json; charset=utf-8",
        ),
    ] {
        let r = assets.response(file).unwrap();
        assert_eq!(r.headers()[header::CONTENT_TYPE], mime);
        assert_eq!(
            r.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        assert!(r.headers().contains_key(header::CONTENT_SECURITY_POLICY));
        assert_eq!(r.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    }
    assert_eq!(
        assets.response("/").unwrap().headers()[header::CACHE_CONTROL],
        "public, max-age=0, must-revalidate"
    );
    for bad in [
        "icon.svg",
        "locale-tr.json",
        "locale-tr.0123456789AB.json",
        "locale-turkish.0123456789ab.json",
        "rolvya-mark.svg.js",
        ".rolvya-mark.svg",
        "chunk.js",
        "app.css.map",
        "font.ttf",
        "font-abc.woff",
    ] {
        let dir = root.path().join(format!("bad-{}", bad.replace('.', "_")));
        write_shell(&dir).await;
        tokio::fs::write(dir.join(bad), "{}").await.unwrap();
        assert!(BrowserAssets::load(&dir).await.is_err(), "{bad} accepted");
    }
    let nested = root.path().join("nested");
    write_shell(&nested).await;
    tokio::fs::create_dir(nested.join("rolvya-dir.abcdefgh.svg"))
        .await
        .unwrap();
    assert!(BrowserAssets::load(&nested).await.is_err());
    let big = root.path().join("big");
    write_shell(&big).await;
    tokio::fs::write(
        big.join("rolvya-big.abcdefgh.svg"),
        vec![b' '; 64 * 1024 + 1],
    )
    .await
    .unwrap();
    assert!(BrowserAssets::load(&big).await.is_err());
    let second = root.path().join("second-app");
    write_shell(&second).await;
    tokio::fs::write(second.join("app.zzzzzzzz.js"), "void 0;")
        .await
        .unwrap();
    assert!(BrowserAssets::load(&second).await.is_err());
}
impl Running {
    async fn new(factor: bool) -> Self {
        Self::from_seed(browser_seed(factor).await, None).await
    }
    async fn from_seed(seed: BrowserSeed, assets: Option<BrowserAssets>) -> Self {
        Self::start(seed, assets, None, None).await
    }
    async fn start(
        seed: BrowserSeed,
        assets: Option<BrowserAssets>,
        proxy: Option<Vec<std::net::IpAddr>>,
        github: Option<crate::controller_keys::github_app::GitHubRemote>,
    ) -> Self {
        Self::start_with(seed, assets, proxy, github, None).await
    }
    async fn start_with(
        seed: BrowserSeed,
        assets: Option<BrowserAssets>,
        proxy: Option<Vec<std::net::IpAddr>>,
        github: Option<crate::controller_keys::github_app::GitHubRemote>,
        model: Option<(ModelAccess, ProviderRegistry)>,
    ) -> Self {
        let assets = match assets {
            Some(a) => a,
            None => fixture_assets(seed.root.path()).await,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!(
            "https://localhost:{}",
            listener.local_addr().unwrap().port()
        );
        let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let der = certificate.cert.der().clone();
        let identity = ServerIdentity::fixture(
            vec![der.clone()],
            PrivatePkcs8KeyDer::from(certificate.signing_key.serialize_der()).into(),
        );
        let mut server = HumanBrowserServer::fixture(seed.auth, identity, &base, assets);
        if let Some(addresses) = proxy {
            HumanBrowserServer::install_proxy(&mut server, addresses).unwrap();
        }
        if let Some(github) = github {
            HumanBrowserServer::install_github(&mut server, Arc::new(github)).unwrap();
        }
        if let Some((access, registry)) = model {
            HumanBrowserServer::install_model(&mut server, access, Arc::new(registry)).unwrap();
        }
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .tls_backend_preconfigured(
                (*crate::controller_keys::worker_auth::https::tls::fixture_client(der)).clone(),
            )
            .build()
            .unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let s = server.clone();
        let task = tokio::spawn(async move {
            s.serve(listener, async {
                let _ = stopped.await;
            })
            .await
        });
        Self {
            server,
            http,
            base,
            stop: Some(stop),
            task,
            seed: SeedRemainder {
                _root: seed.root,
                store: seed.store,
                clock: seed.clock,
                mail: seed.mail,
                user: seed.user,
                email: seed.email,
                credential: seed.credential,
                viewer_email: seed.viewer_email,
                viewer_credential: seed.viewer_credential,
                project: seed.project,
                fingerprint: seed.fingerprint,
                totp: seed.totp,
                recovery: seed.recovery,
            },
        }
    }
    async fn close(mut self) {
        let _ = self.stop.take().unwrap().send(());
        tokio::time::timeout(Duration::from_secs(20), self.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}
#[tokio::test]
async fn genuine_tls_password_cookie_scoped_plan_and_server_logout() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(
        b.call(reqwest::Method::GET, "/api/control/v1/projects", None, None)
            .await
            .0,
        401
    );
    let (status, login) = b.login(&r, false).await;
    assert_eq!(status, 200);
    assert_eq!(login["state"], "authenticated");
    assert!(b.cookies.contains_key("__Host-rolvya"));
    assert!(b.cookies.contains_key("__Host-rolvya-csrf"));
    let (status, session) = b.session().await;
    assert_eq!(status, 200);
    assert_eq!(session["user"], r.seed.user.as_str());
    let csrf = session["csrf"].as_str().unwrap();
    let (status, projects) = b
        .call(reqwest::Method::GET, "/api/control/v1/projects", None, None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(projects.as_array().unwrap().len(), 2);
    let (status, snapshot) = b
        .call(
            reqwest::Method::GET,
            "/api/control/v1/projects/project-a/snapshot",
            None,
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(snapshot["plan"]["fingerprint"], r.seed.fingerprint);
    assert_eq!(snapshot["role"], "owner");
    assert_eq!(snapshot["capabilities"]["events"], true);
    assert!(!snapshot.to_string().contains("PRIVATE-"));
    let old = b.clone();
    assert_eq!(
        b.call(
            reqwest::Method::POST,
            "/api/control/v1/auth/logout",
            Some(serde_json::json!({})),
            Some(csrf)
        )
        .await
        .0,
        200
    );
    assert!(!b.cookies.contains_key("__Host-rolvya"));
    let mut old = old;
    assert_eq!(old.session().await.0, 401);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM task_attempts")
        .fetch_one(&r.seed.store.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    r.close().await;
}
#[tokio::test]
async fn enrolled_totp_is_required_and_wrong_codes_never_expose_session() {
    let r = Running::new(true).await;
    let mut b = Browser::new(&r);
    let (status, login) = b.login(&r, false).await;
    assert_eq!(status, 200);
    assert_eq!(login["state"], "factor_required");
    assert!(!b.cookies.contains_key("__Host-rolvya"));
    assert_eq!(
        b.call(reqwest::Method::GET, "/api/control/v1/projects", None, None)
            .await
            .0,
        401
    );
    b.cookies.remove("__Host-rolvya-flow");
    let csrf = b.initialize().await;
    let code = super::super::tests::code(
        r.seed.totp.as_ref().unwrap(),
        r.seed.clock.load(Ordering::SeqCst),
    );
    // Reinitializing creates a different browser ceremony; it cannot attach the
    // earlier pending login, even when the user knows its current TOTP.
    assert_eq!(
        b.call(
            reqwest::Method::POST,
            "/api/control/v1/auth/factor",
            Some(serde_json::json!({"kind":"totp","code":code.0.as_str()})),
            Some(&csrf)
        )
        .await
        .0,
        401
    );
    r.close().await;
}
#[tokio::test]
async fn governance_changes_invalidate_panel_without_a_scheduler_launch() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let (_, before) = b
        .call(
            reqwest::Method::GET,
            "/api/control/v1/projects/project-a/snapshot",
            None,
            None,
        )
        .await;
    sqlx::query("INSERT INTO human_governance_events(project_id,actor,request_id,event,reference,occurred_at) VALUES(?,?,?,?,?,?)")
        .bind(r.seed.project.as_str()).bind(r.seed.user.as_str()).bind(new_id().unwrap()).bind("review_recorded").bind("offline-test").bind(r.seed.clock.load(Ordering::SeqCst)).execute(&r.seed.store.pool).await.unwrap();
    let (_, after) = b
        .call(
            reqwest::Method::GET,
            "/api/control/v1/projects/project-a/snapshot",
            None,
            None,
        )
        .await;
    assert!(after["cursor"].as_i64().unwrap() > before["cursor"].as_i64().unwrap());
    r.close().await;
}
#[tokio::test]
async fn same_browser_email_confirmation_survives_context_reload_and_is_single_use() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    let csrf = b.initialize().await;
    let (status, pending) = b
        .call(
            reqwest::Method::POST,
            "/api/control/v1/auth/email",
            Some(serde_json::json!({"email":r.seed.email.as_str(),"kind":"otp"})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200);
    let reference = pending["challenge"].as_str().unwrap();
    let token = (r.seed.mail.by_reference)(reference).unwrap();
    let csrf = b.initialize().await;
    let confirmation =
        serde_json::json!({"challenge":reference,"secret":token,"kind":"otp","confirm":true});
    let (status, result) = b
        .call(
            reqwest::Method::POST,
            "/api/control/v1/auth/email/confirm",
            Some(confirmation.clone()),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(result["state"], "authenticated");
    assert_eq!(
        b.call(
            reqwest::Method::POST,
            "/api/control/v1/auth/email/confirm",
            Some(confirmation),
            Some(&csrf)
        )
        .await
        .0,
        401
    );
    r.close().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_review_revalidates_session_before_csrf_delivery() {
    let mut seed = browser_seed(false).await;
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observed = Arc::new(tokio::sync::Notify::new());
    let (release, released) = std::sync::mpsc::sync_channel(1);
    let released = Mutex::new(released);
    let a = armed.clone();
    let o = observed.clone();
    seed.auth.hook = Box::new(move |point| {
        if point == Checkpoint::AfterSessionCommit && a.swap(false, Ordering::SeqCst) {
            o.notify_one();
            released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| AuthError::Unavailable)?;
        }
        Ok(())
    });
    let r = Running::from_seed(seed, None).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    armed.store(true, Ordering::SeqCst);
    let response = tokio::spawn(async move { b.session().await.0 });
    tokio::time::timeout(Duration::from_secs(5), observed.notified())
        .await
        .unwrap();
    sqlx::query("UPDATE human_users SET security_epoch=security_epoch+1 WHERE user_id=?")
        .bind(r.seed.user.as_str())
        .execute(&r.seed.store.pool)
        .await
        .unwrap();
    release.send(()).unwrap();
    assert_eq!(response.await.unwrap(), 401);
    r.close().await;
}
#[test]
fn transport_review_rejects_unrelated_cookie_context() {
    let authority = Arc::new(RequestAuthority::default());
    let guard = authority
        .reserve(Active {
            facts: BrowserFacts {
                secure: true,
                method: Method::Get,
                origin: "https://host.test".to_owned(),
                expected_origin: "https://host.test".to_owned(),
                same_origin: true,
                browser: [1; 32],
                credential: None,
                csrf: None,
                preauth_csrf: false,
                activity: Activity::Background,
                client_key: [2; 32],
            },
            operation: Operation::Read,
            transport: None,
            peer: "127.0.0.1".parse().unwrap(),
            expires: 100,
            evidence: RequestId::new(new_id().unwrap()).unwrap(),
            commitment: [3; 32],
            cookies: Some(vec![header::HeaderValue::from_static(
                "synthetic-response-cookie",
            )]),
            sent: false,
        })
        .unwrap();
    let bad = BrowserContext {
        request_id: guard.context.request_id.clone(),
        evidence: RequestId::new(new_id().unwrap()).unwrap(),
    };
    assert!(authority.cookies(&bad, 10).is_err());
    assert_eq!(authority.cookies(&guard.context, 10).unwrap().len(), 1);
    assert!(authority.cookies(&guard.context, 10).is_err());
}
async fn eventually(check: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stream_capacity_covers_disconnected_producer_during_real_sqlite_contention() {
    use sqlx::{Connection, Executor};
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let (_, snapshot) = b
        .call(
            reqwest::Method::GET,
            "/api/control/v1/projects/project-a/snapshot",
            None,
            None,
        )
        .await;
    let cookies = b
        .cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    let mut stream = r
        .http
        .get(format!(
            "{}/api/control/v1/projects/project-a/events",
            r.base
        ))
        .header("sec-fetch-site", "same-origin")
        .header("cookie", cookies)
        .header("last-event-id", snapshot["eventCursor"].as_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status().as_u16(), 200);
    assert!(stream.chunk().await.unwrap().is_some());
    eventually(|| r.seed.store.pool.num_idle() > 0).await;
    let mut writer = sqlx::SqliteConnection::connect_with(&r.seed.store.pool.connect_options())
        .await
        .unwrap();
    writer.execute("BEGIN IMMEDIATE").await.unwrap();
    let idle = r.seed.store.pool.num_idle();
    eventually(|| r.seed.store.pool.num_idle() < idle).await;
    drop(stream);
    eventually(|| r.server.open_bodies.load(Ordering::SeqCst) == 0).await;
    let active = r.server.active_producers.load(Ordering::SeqCst);
    let capacity_is_held = r.server.streams.available_permits() + active <= 16;
    writer.execute("COMMIT").await.unwrap();
    eventually(|| r.server.active_producers.load(Ordering::SeqCst) == 0).await;
    r.close().await;
    assert!(
        capacity_is_held,
        "disconnected SQL work escaped its stream capacity"
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnected_requests_never_leave_a_transaction_that_blocks_later_reads() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let path = "/api/control/v1/projects/project-a/snapshot";
    let (status, snapshot) = b.call(reqwest::Method::GET, path, None, None).await;
    assert_eq!(status, 200);
    let cookies = b
        .cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    // The panel aborts its event stream whenever its project scope changes. Sweep
    // the disconnect across the whole request, including the open of its transaction.
    for round in 0..120u64 {
        let request = r
            .http
            .get(format!(
                "{}/api/control/v1/projects/project-a/events",
                r.base
            ))
            .header("sec-fetch-site", "same-origin")
            .header("cookie", &cookies)
            .header("last-event-id", snapshot["eventCursor"].as_str().unwrap())
            .send();
        let _ = tokio::time::timeout(Duration::from_micros(200 + round * 137), request).await;
        assert_eq!(
            b.call(reqwest::Method::GET, path, None, None).await.0,
            200,
            "a disconnected request blocked the next read in round {round}"
        );
    }
    r.close().await;
}
/// RC-06: an Owner reads verified archived activity of their own project only, and
/// archived events leave the ordinary panel after 90 days.
#[tokio::test]
async fn archived_activity_is_owner_only_project_scoped_and_never_shown_unverified() {
    use crate::controller_keys::activity::{ActivityArchive, ActivitySigner, fixture::MemoryStore};
    let get = reqwest::Method::GET;
    let base = "/api/control/v1/projects/project-a/activity-archive";
    let scheduler = "/api/control/v1/projects/project-a/activity/scheduler";
    let mut seed = browser_seed(false).await;
    // The fixture clock starts near zero.
    let now = seed.clock.fetch_add(200 * 86_400, Ordering::SeqCst) + 200 * 86_400;
    let old = now - 91 * 86_400;
    for (n, at) in [(1, old), (2, old), (3, now - 89 * 86_400)] {
        sqlx::query("INSERT INTO scheduler_events(project_id,request_id,kind,actor,recorded_at,payload) VALUES('project-a',?,'validate','x',?,'{}')")
            .bind(format!("archive-{n}")).bind(at).execute(&seed.store.pool).await.unwrap();
    }
    // Not configured: nothing is archived, and nothing is hidden, whatever the
    // database remembers of an earlier archive.
    sqlx::query("INSERT INTO activity_checkpoints VALUES('project-a',1,'initial',?,'{\"scheduler\":1000}',0)")
        .bind("a".repeat(64))
        .execute(&seed.store.pool)
        .await
        .unwrap();
    let r = Running::from_seed(seed, None).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.call(get.clone(), base, None, None).await.0, 401);
    assert_eq!(b.login(&r, false).await.0, 200);
    let (status, v) = b.call(get.clone(), base, None, None).await;
    assert_eq!((status, v["error"].as_str()), (404, Some("not_archived")));
    let visible = async |b: &mut Browser| {
        let (status, v) = b.call(get.clone(), scheduler, None, None).await;
        assert_eq!(status, 200);
        v["items"].as_array().unwrap().len()
    };
    let all = visible(&mut b).await;
    assert!(all >= 3);
    r.close().await;

    seed = browser_seed(false).await;
    // The fixture clock starts near zero.
    let now = seed.clock.fetch_add(200 * 86_400, Ordering::SeqCst) + 200 * 86_400;
    let old = now - 91 * 86_400;
    for (n, at) in [(1, old), (2, old), (3, now - 89 * 86_400)] {
        sqlx::query("INSERT INTO scheduler_events(project_id,request_id,kind,actor,recorded_at,payload) VALUES('project-a',?,'validate','PRIVATE-actor',?,'{\"v\":\"PRIVATE-payload\"}')")
            .bind(format!("archive-{n}")).bind(at).execute(&seed.store.pool).await.unwrap();
    }
    let signer = ActivitySigner::from_seed(&[9; 32]).unwrap();
    let (objects, checkpoints) = (
        Arc::new(MemoryStore::default()),
        Arc::new(MemoryStore::default()),
    );
    let archive = Arc::new(ActivityArchive::new(
        objects.clone(),
        checkpoints.clone(),
        signer.public(),
        &seed.auth.key,
    ));
    seed.auth.activity = Some(archive.clone());
    let store = seed.store.clone();
    let project = seed.project.clone();
    // Recent events are covered and stay visible; an uncovered old one does too.
    archive
        .archive(&store, &project, &signer, now)
        .await
        .unwrap();
    sqlx::query("INSERT INTO scheduler_events(project_id,request_id,kind,actor,recorded_at,payload) VALUES('project-a','archive-late','validate','x',?,'{}')")
        .bind(old).execute(&store.pool).await.unwrap();
    let r = Running::from_seed(seed, None).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    assert_eq!(visible(&mut b).await, all + 1 - 2);
    let (status, v) = b.call(get.clone(), base, None, None).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["total"], 1);
    assert!(
        v["checkpoints"][0]["segments"]["routine"]["entries"]
            .as_u64()
            .unwrap()
            >= 3
    );
    let routine = format!("{base}/1/routine");
    let (status, v) = b.call(get.clone(), &routine, None, None).await;
    assert_eq!(status, 200, "{v}");
    assert!(
        v["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["at"] == old)
    );
    assert!(!v.to_string().contains("PRIVATE-"));
    assert_eq!(
        b.call(get.clone(), &format!("{base}/2/routine"), None, None)
            .await
            .0,
        404
    );
    assert_eq!(
        b.call(get.clone(), &format!("{base}/01/routine"), None, None)
            .await
            .0,
        400
    );
    // Reading changes nothing, and nothing can be written there.
    let (_, session) = b.session().await;
    for method in [reqwest::Method::POST, reqwest::Method::DELETE] {
        let (status, _) = b
            .call(
                method,
                &routine,
                Some(serde_json::json!({})),
                session["csrf"].as_str(),
            )
            .await;
        assert!((400..500).contains(&status), "{status}");
    }
    // Another project of the same Owner has its own, empty chain.
    let (status, v) = b
        .call(
            get.clone(),
            "/api/control/v1/projects/project-b/activity-archive",
            None,
            None,
        )
        .await;
    assert_eq!((status, v["total"].as_u64()), (200, Some(0)));
    let (status, _) = b
        .call(
            get.clone(),
            "/api/control/v1/projects/project-z/activity-archive",
            None,
            None,
        )
        .await;
    assert_eq!(status, 403);
    // A Viewer reads the panel, not the archive.
    let mut viewer = Browser::new(&r);
    assert_eq!(viewer.login(&r, true).await.0, 200);
    assert_eq!(visible(&mut viewer).await, all + 1 - 2);
    for path in [base, routine.as_str()] {
        assert_eq!(viewer.call(get.clone(), path, None, None).await.0, 403);
    }
    // Evidence that does not verify is not shown at all.
    let name = objects.0.lock().unwrap().keys().next().unwrap().clone();
    let saved = objects.0.lock().unwrap().remove(&name).unwrap();
    let (status, v) = b.call(get.clone(), &routine, None, None).await;
    assert_eq!(
        (status, v["error"].as_str()),
        (409, Some("archive_unverified"))
    );
    objects.0.lock().unwrap().insert(name, saved);
    assert_eq!(b.call(get.clone(), &routine, None, None).await.0, 200);
    // Authority withdrawn while storage is being read.
    let gate = Arc::new((tokio::sync::Notify::new(), tokio::sync::Notify::new()));
    *objects.1.lock().unwrap() = Some(gate.clone());
    let mut slow = b.clone();
    let path = routine.clone();
    let request =
        tokio::spawn(async move { slow.call(reqwest::Method::GET, &path, None, None).await });
    gate.0.notified().await;
    let epoch = "UPDATE human_users SET security_epoch=security_epoch+? WHERE user_id=?";
    sqlx::query(epoch)
        .bind(1)
        .bind(r.seed.user.as_str())
        .execute(&store.pool)
        .await
        .unwrap();
    *objects.1.lock().unwrap() = None;
    gate.1.notify_one();
    let (status, v) = request.await.unwrap();
    // Later reads of the same request are not held any more.
    assert!(matches!(status, 401 | 403), "{status} {v}");
    assert!(v["entries"].is_null());
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    // Rows that no longer match their archive are not shown from it.
    sqlx::query("DROP TRIGGER immutable_scheduler_events_update")
        .execute(&store.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE scheduler_events SET actor='rewritten' WHERE request_id='archive-1'")
        .execute(&store.pool)
        .await
        .unwrap();
    let (status, v) = b.call(get.clone(), &routine, None, None).await;
    assert_eq!(
        (status, v["error"].as_str()),
        (409, Some("archive_unverified"))
    );
    checkpoints.0.lock().unwrap().clear();
    for path in [base, routine.as_str()] {
        let (status, v) = b.call(get.clone(), path, None, None).await;
        assert_eq!(
            (status, v["error"].as_str()),
            (409, Some("archive_unverified"))
        );
    }
    r.close().await;
}
#[tokio::test]
async fn foreground_interaction_intents_are_single_use_and_background_reads_never_extend_idle() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let (_, initial) = b.session().await;
    let csrf = initial["csrf"].as_str().unwrap().to_owned();
    r.seed.clock.fetch_add(3600, Ordering::SeqCst);
    let (_, background) = b.session().await;
    assert_eq!(background["lastHumanAt"], initial["lastHumanAt"]);
    let (status, intent) = b
        .call(
            reqwest::Method::POST,
            "/api/control/v1/auth/activity",
            Some(serde_json::json!({})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200);
    let input = serde_json::json!({"intent":intent["intent"],"issued":intent["issued"]});
    let (status, recorded) = b
        .call(
            reqwest::Method::POST,
            "/api/control/v1/auth/interaction",
            Some(input.clone()),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(recorded["state"], "interaction_recorded");
    r.seed.clock.fetch_add(1, Ordering::SeqCst);
    assert_eq!(
        b.call(
            reqwest::Method::POST,
            "/api/control/v1/auth/interaction",
            Some(input),
            Some(&csrf)
        )
        .await
        .0,
        401
    );
    let (_, current) = b.session().await;
    assert_eq!(
        current["lastHumanAt"].as_i64().unwrap(),
        r.seed.clock.load(Ordering::SeqCst) - 1
    );
    r.close().await;
}

#[test]
fn browser_bundle_accepts_entry_and_stylesheet_in_either_directory_order() {
    use super::assets::record_bundle;
    for names in [
        ["app.0123456789ab.js", "app.0123456789ab.css"],
        ["app.0123456789ab.css", "app.0123456789ab.js"],
    ] {
        let (mut app, mut stylesheet) = (None, None);
        for name in names {
            record_bundle(name, &mut app, &mut stylesheet).unwrap();
        }
        assert_eq!(app.as_deref(), Some("app.0123456789ab.js"));
        assert_eq!(stylesheet.as_deref(), Some("app.0123456789ab.css"));
    }
    for names in [
        ["app.0123456789ab.js", "app.ba9876543210.js"],
        ["app.0123456789ab.css", "app.ba9876543210.css"],
    ] {
        let (mut app, mut stylesheet) = (None, None);
        record_bundle(names[0], &mut app, &mut stylesheet).unwrap();
        assert!(record_bundle(names[1], &mut app, &mut stylesheet).is_err());
    }
}

#[tokio::test]
async fn a_trusted_proxy_names_each_visitor_and_limits_stay_separate() {
    let local = "127.0.0.1".parse().unwrap();
    let r = Running::start(browser_seed(false).await, None, Some(vec![local]), None).await;
    let port = r.base.rsplit(':').next().unwrap().to_owned();
    let visitor = |ip: &str| {
        let mut b = Browser::new(&r);
        b.forwarded = vec![
            ("x-forwarded-for", ip.to_owned()),
            ("x-forwarded-proto", "https".to_owned()),
            ("x-forwarded-host", format!("localhost:{port}")),
        ];
        b
    };
    // The fixture itself has already signed in once.
    let clients = async || {
        sqlx::query_scalar::<_, i64>("SELECT count(DISTINCT client_key) FROM human_attempts")
            .fetch_one(&r.seed.store.pool)
            .await
            .unwrap()
    };
    let before = clients().await;
    let mut owner = visitor("203.0.113.7");
    assert_eq!(owner.login(&r, false).await.0, 200);
    assert_eq!(owner.session().await.0, 200);
    let mut viewer = visitor("2001:db8::7");
    assert_eq!(viewer.login(&r, true).await.0, 200);
    assert_eq!(clients().await, before + 2);
    // One visitor uses up its request allowance; the other shares the proxy, not the limit.
    let path = "/api/control/v1/auth/context";
    let mut noisy = visitor("198.51.100.9");
    let mut refused = false;
    for _ in 0..121 {
        refused = noisy
            .raw(reqwest::Method::GET, path, None, None)
            .await
            .status()
            != 200;
    }
    assert!(refused);
    assert_eq!(owner.session().await.0, 200);
    let mut fresh = visitor("198.51.100.10");
    assert_eq!(
        fresh
            .raw(reqwest::Method::GET, path, None, None)
            .await
            .status(),
        200
    );
    // Without the headers, or with two visitors named, nothing is served.
    let mut bare = Browser::new(&r);
    assert_eq!(
        bare.raw(reqwest::Method::GET, "/health/live", None, None)
            .await
            .status(),
        401
    );
    let mut spoofed = visitor("198.51.100.11");
    spoofed
        .forwarded
        .push(("x-forwarded-for", "203.0.113.7".to_owned()));
    assert_eq!(
        spoofed
            .raw(reqwest::Method::GET, path, None, None)
            .await
            .status(),
        401
    );
    r.close().await;
}
#[tokio::test]
async fn only_the_configured_proxy_reaches_the_listener() {
    let elsewhere = "192.0.2.1".parse().unwrap();
    let r = Running::start(browser_seed(false).await, None, Some(vec![elsewhere]), None).await;
    let request = r
        .http
        .get(format!("{}/health/live", r.base))
        .header("x-forwarded-for", "192.0.2.1")
        .header("x-forwarded-proto", "https");
    assert!(request.send().await.is_err());
    r.close().await;
    // Without a configured proxy the same headers are refused.
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    let path = "/health/live";
    assert_eq!(
        b.raw(reqwest::Method::GET, path, None, None).await.status(),
        200
    );
    b.forwarded = vec![("x-forwarded-for", "203.0.113.7".to_owned())];
    assert_eq!(
        b.raw(reqwest::Method::GET, path, None, None).await.status(),
        401
    );
    r.close().await;
}

/// The session and the project are checked in two transactions. A revocation between them
/// ends the login; it is not a refusal of the project (which would keep the panel open).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_revoked_between_its_check_and_the_project_check_is_unauthorized() {
    let mut seed = browser_seed(false).await;
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reached = Arc::new(tokio::sync::Notify::new());
    let (release, released) = std::sync::mpsc::sync_channel(1);
    let released = Mutex::new(released);
    let (a, o) = (armed.clone(), reached.clone());
    seed.auth.hook = Box::new(move |point| {
        if point == Checkpoint::AfterSessionInspection && a.swap(false, Ordering::SeqCst) {
            o.notify_one();
            let released = released.lock().unwrap();
            released
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| AuthError::Unavailable)?;
        }
        Ok(())
    });
    let r = Running::from_seed(seed, None).await;
    let revoke = async || {
        reached.notified().await;
        sqlx::query("UPDATE human_users SET security_epoch=security_epoch+1 WHERE user_id=?")
            .bind(r.seed.user.as_str())
            .execute(&r.seed.store.pool)
            .await
            .unwrap();
        release.send(()).unwrap();
    };
    let project = "/api/control/v1/projects/project-a";
    for kind in ["snapshot", "events", "attempts"] {
        let mut b = Browser::new(&r);
        assert_eq!(b.login(&r, false).await.0, 200);
        let path = format!("{project}/{kind}");
        armed.store(true, Ordering::SeqCst);
        let request = b.raw(reqwest::Method::GET, &path, None, None);
        let (response, ()) = tokio::join!(request, revoke());
        assert_eq!(response.status(), 401, "{kind}");
    }
    // The same revocation while an accepted stream is open.
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let path = format!("{project}/events");
    let stream = b.raw(reqwest::Method::GET, &path, None, None).await;
    assert_eq!(stream.status(), 200);
    armed.store(true, Ordering::SeqCst);
    let (text, ()) = tokio::join!(stream.text(), revoke());
    let text = text.unwrap();
    assert!(text.contains("event: unauthorized"), "{text}");
    assert!(!text.contains("event: forbidden"), "{text}");
    // Without a revocation a foreign project is still refused as a project.
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    for kind in ["snapshot", "events"] {
        let path = format!("/api/control/v1/projects/unknown/{kind}");
        let response = b.raw(reqwest::Method::GET, &path, None, None).await;
        assert_eq!(response.status(), 403, "{kind}");
    }
    r.close().await;
}

/// ADR 0054: the first enrolled human creates a project and owns it; nobody else can.
#[tokio::test]
async fn only_the_first_human_creates_a_project_and_a_repeat_creates_nothing() {
    let r = Running::new(false).await;
    let path = "/api/control/v1/projects";
    let (get, post) = (reqwest::Method::GET, reqwest::Method::POST);
    let key = "ab".repeat(16);
    let id = format!("prj-{key}");
    let body = |name: &str, request: &str| Some(serde_json::json!({"name":name,"request":request}));
    let count = |sql: &'static str| {
        let pool = r.seed.store.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let projects = "SELECT count(*) FROM projects";
    let before = count(projects).await;

    let mut stranger = Browser::new(&r);
    assert_eq!(
        stranger
            .call(post.clone(), path, body("X", &key), None)
            .await
            .0,
        401
    );
    let mut viewer = Browser::new(&r);
    assert_eq!(viewer.login(&r, true).await.0, 200);
    let (_, session) = viewer.session().await;
    assert_eq!(session["createsProjects"], false);
    let csrf = session["csrf"].as_str().unwrap().to_owned();
    let (status, denied) = viewer
        .call(post.clone(), path, body("X", &key), Some(&csrf))
        .await;
    assert_eq!(
        (status, &denied["error"]),
        (403, &"project_creation_denied".into())
    );
    assert_eq!(
        viewer.session().await.0,
        200,
        "a refusal is not a lost login"
    );

    let mut owner = Browser::new(&r);
    assert_eq!(owner.login(&r, false).await.0, 200);
    let (_, session) = owner.session().await;
    assert_eq!(session["createsProjects"], true);
    let csrf = session["csrf"].as_str().unwrap().to_owned();
    assert_eq!(
        owner
            .call(post.clone(), path, body("X", &key), None)
            .await
            .0,
        401,
        "CSRF is required"
    );
    let long = "x".repeat(121);
    for (name, request) in [
        ("", key.as_str()),
        ("  ", &key),
        ("a\nb", &key),
        (&long, &key),
        ("X", "short"),
        ("X", &"AB".repeat(16)),
    ] {
        let status = owner
            .call(post.clone(), path, body(name, request), Some(&csrf))
            .await
            .0;
        assert!(
            (400..500).contains(&status) && status != 401,
            "{name:?} {status}"
        );
    }
    assert_eq!(count(projects).await, before);

    for _ in 0..2 {
        let (status, made) = owner
            .call(post.clone(), path, body(" İlk proje ", &key), Some(&csrf))
            .await;
        assert_eq!((status, made["project"].as_str()), (200, Some(id.as_str())));
    }
    let (status, reused) = owner
        .call(post.clone(), path, body("Other", &key), Some(&csrf))
        .await;
    assert_eq!((status, &reused["error"]), (409, &"request_reused".into()));
    assert_eq!(count(projects).await, before + 1);

    let (_, list) = owner.call(get.clone(), path, None, None).await;
    let mine = list
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap();
    assert_eq!(mine["name"], "İlk proje");
    let (_, list) = viewer.call(get.clone(), path, None, None).await;
    assert!(list.as_array().unwrap().iter().all(|p| p["id"] != id));
    assert_eq!(
        viewer
            .call(get.clone(), &format!("{path}/{id}/plan/review"), None, None)
            .await
            .0,
        403
    );
    // The Owner role is real: an Owner-only read answers "no plan", not "denied".
    let (status, review) = owner
        .call(get.clone(), &format!("{path}/{id}/plan/review"), None, None)
        .await;
    assert_eq!((status, &review["error"]), (404, &"no_plan".into()));
    // Creation grants no budget, plan or work, and the recorded scheduler is no human.
    for sql in [
        "SELECT count(*) FROM budget_approvals WHERE project_id LIKE 'prj-%'",
        "SELECT count(*) FROM financial_accounts WHERE project_id LIKE 'prj-%'",
        "SELECT count(*) FROM plan_versions WHERE project_id LIKE 'prj-%'",
        "SELECT count(*) FROM projects p JOIN human_users u ON u.user_id=p.owner_actor WHERE project_id LIKE 'prj-%'",
    ] {
        assert_eq!(count(sql).await, 0, "{sql}");
    }
    assert_eq!(
        count("SELECT count(*) FROM human_governance_events WHERE project_id LIKE 'prj-%' AND event='project_created'").await,
        1
    );
    for sql in [
        "UPDATE project_profiles SET name='x'",
        "DELETE FROM project_profiles",
    ] {
        assert!(sqlx::query(sql).execute(&r.seed.store.pool).await.is_err());
    }
    for n in count(projects).await..100 {
        sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES(?,'seed')")
            .bind(format!("seed-{n}"))
            .execute(&r.seed.store.pool)
            .await
            .unwrap();
    }
    let (status, full) = owner
        .call(post, path, body("One more", &"cd".repeat(16)), Some(&csrf))
        .await;
    assert_eq!((status, &full["error"]), (409, &"project_limit".into()));
    r.close().await;
}
