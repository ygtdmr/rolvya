use super::*;
const GET: reqwest::Method = reqwest::Method::GET;
const POST: reqwest::Method = reqwest::Method::POST;
#[tokio::test]
async fn genuine_totp_and_one_use_recovery_complete_only_the_bound_pending_login() {
    let r = Running::new(true).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.1["state"], "factor_required");
    let csrf = b.initialize().await;
    let code = super::super::super::tests::code(
        r.seed.totp.as_ref().unwrap(),
        r.seed.clock.load(Ordering::SeqCst),
    );
    let (status, result) = b
        .call(
            POST,
            "/api/control/v1/auth/factor",
            Some(serde_json::json!({"kind":"totp","code":code.0.as_str()})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(result["state"], "authenticated");
    let (_, session) = b.session().await;
    assert_eq!(session["assurance"], "totp");
    let csrf = session["csrf"].as_str().unwrap();
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/logout",
            Some(serde_json::json!({})),
            Some(csrf)
        )
        .await
        .0,
        200
    );
    assert_eq!(b.login(&r, false).await.1["state"], "factor_required");
    let csrf = b.initialize().await;
    let recovery = r.seed.recovery[0].as_str();
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/factor",
            Some(serde_json::json!({"kind":"recovery","code":recovery})),
            Some(&csrf)
        )
        .await
        .0,
        200
    );
    assert_eq!(b.session().await.1["assurance"], "recovery");
    let mut other = Browser::new(&r);
    assert_eq!(other.login(&r, false).await.1["state"], "factor_required");
    let csrf = other.initialize().await;
    assert_eq!(
        other
            .call(
                POST,
                "/api/control/v1/auth/factor",
                Some(serde_json::json!({"kind":"recovery","code":recovery})),
                Some(&csrf)
            )
            .await
            .0,
        401
    );
    assert!(!other.cookies.contains_key("__Host-rolvya"));
    r.close().await;
}
#[tokio::test]
async fn transport_denials_are_uniform_scoped_and_have_no_session_side_effects() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    let csrf = b.initialize().await;
    let mut denials = Vec::new();
    for email in [r.seed.email.as_str(), "unknown@example.invalid"] {
        denials.push(
            b.call(
                POST,
                "/api/control/v1/auth/password",
                Some(serde_json::json!({"email":email,"password":"synthetic-wrong-password"})),
                Some(&csrf),
            )
            .await,
        );
    }
    assert_eq!(denials[0], denials[1]);
    assert_eq!(denials[0].0, 401);
    let password = serde_json::json!({"email":r.seed.email.as_str(),"password":std::str::from_utf8(&r.seed.credential.0).unwrap()});
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/password",
            Some(password.clone()),
            Some("wrong")
        )
        .await
        .0,
        401
    );
    let cookie = b
        .cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    for (key, value) in [
        ("origin", "https://evil.invalid"),
        ("x-forwarded-proto", "https"),
        ("authorization", "Bearer synthetic-worker-credential"),
    ] {
        let mut req = r
            .http
            .post(format!("{}/api/control/v1/auth/password", r.base))
            .header("sec-fetch-site", "same-origin")
            .header("cookie", &cookie)
            .header("x-rolvya-csrf", &csrf)
            .header("content-type", "application/json")
            .body(serde_json::to_vec(&password).unwrap());
        if key != "origin" {
            req = req.header("origin", &r.base)
        }
        assert_eq!(
            req.header(key, value)
                .send()
                .await
                .unwrap()
                .status()
                .as_u16(),
            401
        );
    }
    for body in [
        "{".to_owned(),
        "x".repeat(4097),
        "{\"unknown\":true}".to_owned(),
    ] {
        let response = r
            .http
            .post(format!("{}/api/control/v1/auth/password", r.base))
            .header("sec-fetch-site", "same-origin")
            .header("origin", &r.base)
            .header("cookie", &cookie)
            .header("x-rolvya-csrf", &csrf)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 400);
    }
    assert!(!b.cookies.contains_key("__Host-rolvya"));
    assert_eq!(b.login(&r, true).await.0, 200);
    let (_, projects) = b.call(GET, "/api/control/v1/projects", None, None).await;
    assert_eq!(projects.as_array().unwrap().len(), 1);
    assert_eq!(
        b.call(
            GET,
            "/api/control/v1/projects/project-b/snapshot",
            None,
            None
        )
        .await
        .0,
        403
    );
    assert_eq!(
        b.call(
            GET,
            "/api/control/v1/projects/project-a/snapshot",
            None,
            None
        )
        .await
        .1["role"],
        "viewer"
    );
    r.close().await;
}
#[tokio::test]
async fn unavailable_outgoing_mail_never_claims_delivery_or_issues_an_email_session() {
    let mut seed = browser_seed(false).await;
    seed.auth.mail = Arc::new(Unimplemented);
    seed.auth.delivery = Arc::new(Unimplemented);
    let r = Running::from_seed(seed, None).await;
    let mut b = Browser::new(&r);
    let (_, context) = b
        .call(GET, "/api/control/v1/auth/context", None, None)
        .await;
    assert_eq!(context["email"], false);
    let csrf = context["csrf"].as_str().unwrap();
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/email",
            Some(serde_json::json!({"email":r.seed.email.as_str(),"kind":"magic_link"})),
            Some(csrf)
        )
        .await
        .0,
        503
    );
    assert!(!b.cookies.contains_key("__Host-rolvya"));
    r.close().await;
}
#[tokio::test]
async fn concurrent_rotation_has_one_winner_and_lost_response_cannot_restore_old_generation() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let csrf = b.session().await.1["csrf"].as_str().unwrap().to_owned();
    let mut stale = b.clone();
    let mut second = b.clone();
    let (a, c) = tokio::join!(
        b.call(
            POST,
            "/api/control/v1/auth/renew",
            Some(serde_json::json!({})),
            Some(&csrf)
        ),
        second.call(
            POST,
            "/api/control/v1/auth/renew",
            Some(serde_json::json!({})),
            Some(&csrf)
        )
    );
    let mut statuses = [a.0, c.0];
    statuses.sort();
    assert_eq!(statuses, [200, 401]);
    assert_eq!(stale.session().await.0, 401);
    let current = if a.0 == 200 { &mut b } else { &mut second };
    assert_eq!(current.session().await.1["generation"], 2);
    r.close().await;
}
#[tokio::test]
async fn interaction_expiry_generation_concurrency_and_ignored_writes_fail_closed() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let csrf = b.session().await.1["csrf"].as_str().unwrap().to_owned();
    let prepare =
        |x: &serde_json::Value| serde_json::json!({"intent":x["intent"],"issued":x["issued"]});
    let (_, intent) = b
        .call(
            POST,
            "/api/control/v1/auth/activity",
            Some(serde_json::json!({})),
            Some(&csrf),
        )
        .await;
    let mut protected: Vec<Zeroizing<Vec<u8>>> = b
        .cookies
        .values()
        .map(|v| Zeroizing::new(v.as_bytes().to_vec()))
        .collect();
    protected.push(Zeroizing::new(r.seed.credential.0.to_vec()));
    protected.push(Zeroizing::new(csrf.as_bytes().to_vec()));
    protected.push(Zeroizing::new(
        intent["intent"].as_str().unwrap().as_bytes().to_vec(),
    ));
    let snapshot = r.seed._root.path().join("browser-secret-scan.sqlite");
    r.seed.store.snapshot(&snapshot).await.unwrap();
    let mut files = vec![snapshot];
    for entry in std::fs::read_dir(r.seed._root.path().join("data")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            files.push(entry.path());
        }
    }
    for file in files {
        let bytes = tokio::fs::read(file).await.unwrap();
        assert!(
            protected.iter().all(|secret| !bytes
                .windows(secret.len())
                .any(|part| part == secret.as_slice())),
            "recognizable browser credential appeared in database/WAL/snapshot"
        );
    }
    r.seed.clock.fetch_add(60, Ordering::SeqCst);
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/interaction",
            Some(prepare(&intent)),
            Some(&csrf)
        )
        .await
        .0,
        401
    );
    let (_, intent) = b
        .call(
            POST,
            "/api/control/v1/auth/activity",
            Some(serde_json::json!({})),
            Some(&csrf),
        )
        .await;
    let mut other = b.clone();
    let input = prepare(&intent);
    let (a, c) = tokio::join!(
        b.call(
            POST,
            "/api/control/v1/auth/interaction",
            Some(input.clone()),
            Some(&csrf)
        ),
        other.call(
            POST,
            "/api/control/v1/auth/interaction",
            Some(input),
            Some(&csrf)
        )
    );
    let mut statuses = [a.0, c.0];
    statuses.sort();
    assert_eq!(statuses, [200, 401]);
    let (_, intent) = b
        .call(
            POST,
            "/api/control/v1/auth/activity",
            Some(serde_json::json!({})),
            Some(&csrf),
        )
        .await;
    let before = b.session().await.1["lastHumanAt"].clone();
    r.seed.clock.fetch_add(10, Ordering::SeqCst);
    sqlx::query("CREATE TRIGGER browser_test_ignore BEFORE UPDATE ON human_sessions BEGIN SELECT RAISE(IGNORE); END").execute(&r.seed.store.pool).await.unwrap();
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/interaction",
            Some(prepare(&intent)),
            Some(&csrf)
        )
        .await
        .0,
        401
    );
    sqlx::query("DROP TRIGGER browser_test_ignore")
        .execute(&r.seed.store.pool)
        .await
        .unwrap();
    assert_eq!(b.session().await.1["lastHumanAt"], before);
    // Rollback preserved the unconsumed intent; a fresh valid effect is allowed once.
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/interaction",
            Some(prepare(&intent)),
            Some(&csrf)
        )
        .await
        .0,
        200
    );
    let (_, intent) = b
        .call(
            POST,
            "/api/control/v1/auth/activity",
            Some(serde_json::json!({})),
            Some(&csrf),
        )
        .await;
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/renew",
            Some(serde_json::json!({})),
            Some(&csrf)
        )
        .await
        .0,
        200
    );
    let csrf = b.session().await.1["csrf"].as_str().unwrap().to_owned();
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/interaction",
            Some(prepare(&intent)),
            Some(&csrf)
        )
        .await
        .0,
        401
    );
    r.close().await;
}
#[tokio::test]
async fn live_project_reads_do_not_exhaust_login_and_logout_rate_capacity() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let csrf = b.session().await.1["csrf"].as_str().unwrap().to_owned();
    // Supported live reads across tabs must not consume the authentication bucket.
    for _ in 0..160 {
        assert_eq!(
            b.call(GET, "/api/control/v1/projects", None, None).await.0,
            200
        );
    }
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/logout",
            Some(serde_json::json!({})),
            Some(&csrf)
        )
        .await
        .0,
        200
    );
    r.close().await;
}
#[tokio::test]
async fn logout_requires_actual_revocation_and_audit_even_when_sqlite_ignores_writes() {
    let r = Running::new(false).await;
    use sqlx::Connection;
    let mut control = sqlx::SqliteConnection::connect_with(&r.seed.store.pool.connect_options())
        .await
        .unwrap();
    let mut first = Browser::new(&r);
    let mut second = Browser::new(&r);
    let mut viewer = Browser::new(&r);
    assert_eq!(first.login(&r, false).await.0, 200);
    assert_eq!(second.login(&r, false).await.0, 200);
    assert_eq!(viewer.login(&r, true).await.0, 200);
    let (_, session) = first.session().await;
    let csrf = session["csrf"].as_str().unwrap().to_owned();
    let other = second.session().await.1["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM human_session_events")
        .fetch_one(&r.seed.store.pool)
        .await
        .unwrap();
    sqlx::query("CREATE TRIGGER browser_ignore_revocation BEFORE UPDATE ON human_sessions WHEN NEW.revoked_at IS NOT NULL BEGIN SELECT RAISE(IGNORE); END").execute(&mut control).await.unwrap();
    assert_eq!(
        first
            .call(
                POST,
                "/api/control/v1/auth/logout",
                Some(serde_json::json!({})),
                Some(&csrf)
            )
            .await
            .0,
        503
    );
    assert_eq!(first.session().await.0, 200);
    sqlx::query("DROP TRIGGER browser_ignore_revocation")
        .execute(&mut control)
        .await
        .unwrap();
    // A partial all-device update must roll back the already-updated families.
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE TRIGGER browser_ignore_revocation BEFORE UPDATE ON human_sessions WHEN NEW.revoked_at IS NOT NULL AND OLD.session_id='{other}' BEGIN SELECT RAISE(IGNORE); END"))).execute(&mut control).await.unwrap();
    assert_eq!(
        first
            .call(
                POST,
                "/api/control/v1/auth/logout-all",
                Some(serde_json::json!({})),
                Some(&csrf)
            )
            .await
            .0,
        503
    );
    assert_eq!(first.session().await.0, 200);
    assert_eq!(second.session().await.0, 200);
    sqlx::query("DROP TRIGGER browser_ignore_revocation")
        .execute(&mut control)
        .await
        .unwrap();
    sqlx::query("CREATE TRIGGER browser_ignore_audit BEFORE INSERT ON human_session_events BEGIN SELECT RAISE(IGNORE); END").execute(&mut control).await.unwrap();
    assert_eq!(
        first
            .call(
                POST,
                "/api/control/v1/auth/logout",
                Some(serde_json::json!({})),
                Some(&csrf)
            )
            .await
            .0,
        503
    );
    assert_eq!(first.session().await.0, 200);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM human_session_events")
            .fetch_one(&r.seed.store.pool)
            .await
            .unwrap(),
        events
    );
    sqlx::query("DROP TRIGGER browser_ignore_audit")
        .execute(&mut control)
        .await
        .unwrap();
    assert_eq!(
        first
            .call(
                POST,
                "/api/control/v1/auth/logout-all",
                Some(serde_json::json!({})),
                Some(&csrf)
            )
            .await
            .0,
        200
    );
    assert_eq!(second.session().await.0, 401);
    assert_eq!(viewer.session().await.0, 200);
    r.close().await;
}
#[tokio::test]
async fn logout_revokes_same_browser_pending_factor_authority_even_if_block_writes_are_ignored() {
    use sqlx::{Connection, Executor};
    let r = Running::new(true).await;
    let mut control = sqlx::SqliteConnection::connect_with(&r.seed.store.pool.connect_options())
        .await
        .unwrap();
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.1["state"], "factor_required");
    let preauth = b.initialize().await;
    let code = super::super::super::tests::code(
        r.seed.totp.as_ref().unwrap(),
        r.seed.clock.load(Ordering::SeqCst),
    );
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/factor",
            Some(serde_json::json!({"kind":"totp","code":code.0.as_str()})),
            Some(&preauth)
        )
        .await
        .0,
        200
    );
    let csrf = b.session().await.1["csrf"].as_str().unwrap().to_owned();
    assert_eq!(b.login(&r, false).await.1["state"], "factor_required");
    let mut pending = b.clone();
    r.seed.clock.fetch_add(30, Ordering::SeqCst);
    let next = super::super::super::tests::code(
        r.seed.totp.as_ref().unwrap(),
        r.seed.clock.load(Ordering::SeqCst),
    );
    control.execute("CREATE TRIGGER browser_ignore_primary_block BEFORE INSERT ON human_primary_blocks BEGIN SELECT RAISE(IGNORE); END").await.unwrap();
    let status = b
        .call(
            POST,
            "/api/control/v1/auth/logout",
            Some(serde_json::json!({})),
            Some(&csrf),
        )
        .await
        .0;
    if status == 200 {
        // Reproduce the unsafe effect, rather than only an unexpected status.
        assert_eq!(
            pending
                .call(
                    POST,
                    "/api/control/v1/auth/factor",
                    Some(serde_json::json!({"kind":"totp","code":next.0.as_str()})),
                    Some(&preauth)
                )
                .await
                .0,
            401,
            "logout claimed success but left same-browser pending factor authority usable"
        );
    }
    assert_eq!(status, 503);
    assert_eq!(b.session().await.0, 200); // Unconfirmed logout rolled back all effects.
    control
        .execute("DROP TRIGGER browser_ignore_primary_block")
        .await
        .unwrap();
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/logout",
            Some(serde_json::json!({})),
            Some(&csrf)
        )
        .await
        .0,
        200
    );
    assert_eq!(
        pending
            .call(
                POST,
                "/api/control/v1/auth/factor",
                Some(serde_json::json!({"kind":"totp","code":next.0.as_str()})),
                Some(&preauth)
            )
            .await
            .0,
        401
    );
    r.close().await;
}

#[tokio::test]
async fn browser_owner_budget_increase_requires_fresh_proof_and_never_dispatches() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let (_, s) = b.session().await;
    let csrf = s["csrf"].as_str().unwrap();
    let proposal = serde_json::json!({"expectedVersion":1,"currency":"USD","previous":"20000","total":"25000","confirm":true});
    let path = "/api/control/v1/projects/project-a/budget";
    let (status, prepared) = b
        .call(
            POST,
            path,
            Some(serde_json::json!({"stage":"prepare","proposal":proposal})),
            Some(csrf),
        )
        .await;
    assert_eq!(
        status, 200,
        "A current Owner may prepare one exact proposal"
    );
    let action = prepared["action"].as_str().unwrap();
    let (_, duplicate) = b
        .call(
            POST,
            path,
            Some(serde_json::json!({"stage":"prepare","proposal":proposal})),
            Some(csrf),
        )
        .await;
    assert_eq!(duplicate["action"], action);
    assert_ne!(
        b.call(
            POST,
            path,
            Some(serde_json::json!({"stage":"execute","proposal":proposal,"action":action})),
            Some(csrf)
        )
        .await
        .0,
        200
    );
    assert_ne!(b.call(POST,path,Some(serde_json::json!({"stage":"password","proposal":proposal,"action":action,"password":"incorrect-password","totp":null})),Some(csrf)).await.0,200);
    let password = std::str::from_utf8(&r.seed.credential.0).unwrap();
    assert_eq!(b.call(POST,path,Some(serde_json::json!({"stage":"password","proposal":proposal,"action":action,"password":password,"totp":null})),Some(csrf)).await.0,200);
    assert_eq!(
        b.call(
            POST,
            path,
            Some(serde_json::json!({"stage":"execute","proposal":proposal,"action":action})),
            Some(csrf)
        )
        .await
        .0,
        200
    );
    assert_ne!(
        b.call(
            POST,
            path,
            Some(serde_json::json!({"stage":"execute","proposal":proposal,"action":action})),
            Some(csrf)
        )
        .await
        .0,
        200
    );
    let (_, snapshot) = b
        .call(
            GET,
            "/api/control/v1/projects/project-a/snapshot",
            None,
            None,
        )
        .await;
    assert_eq!(snapshot["finance"]["ceiling"], "25000");
    assert_eq!(snapshot["finance"]["version"], 2);
    let attempts: i64 = sqlx::query_scalar("SELECT count(*) FROM task_attempts")
        .fetch_one(&r.seed.store.pool)
        .await
        .unwrap();
    assert_eq!(attempts, 0, "Approval cannot dispatch or reserve work");
    r.close().await;
}

/// ADR 0056 over the real TLS adapter: the hold, its refusals and its exact release.
#[tokio::test]
async fn browser_owner_releases_a_restore_hold_only_with_the_reviewed_evidence_and_a_password() {
    let r = Running::new(false).await;
    sqlx::query("INSERT INTO controller_restore_holds VALUES(?,?,?,?)")
        .bind("a1".repeat(32))
        .bind("b1".repeat(32))
        .bind("c1".repeat(32))
        .bind(r.seed.clock.load(Ordering::SeqCst))
        .execute(&r.seed.store.pool)
        .await
        .unwrap();
    let path = "/api/control/v1/projects/project-a/restore-release";
    let snapshot = "/api/control/v1/projects/project-a/snapshot";
    let mut viewer = Browser::new(&r);
    assert_eq!(viewer.login(&r, true).await.0, 200);
    assert_eq!(viewer.call(GET, path, None, None).await.0, 403);
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let (_, s) = b.session().await;
    let csrf = s["csrf"].as_str().unwrap();
    let (status, v) = b.call(GET, path, None, None).await;
    assert_eq!(status, 200);
    assert_eq!(v["hold"]["blocked"], false);
    assert_eq!(
        b.call(GET, snapshot, None, None).await.1["recoveryRequired"],
        true
    );
    let proposal = |evidence: &serde_json::Value, confirm: bool| serde_json::json!({"restore":v["hold"]["restore"],"evidence":evidence,"confirm":confirm});
    let exact = proposal(&v["hold"]["evidence"], true);
    let mut post = async |body: serde_json::Value| b.call(POST, path, Some(body), Some(csrf)).await;
    for (bad, status) in [
        (proposal(&v["hold"]["evidence"], false), 400),
        (proposal(&"0".repeat(64).into(), true), 409),
    ] {
        assert_eq!(
            post(serde_json::json!({"stage":"prepare","proposal":bad}))
                .await
                .0,
            status
        );
    }
    let (status, prepared) = post(serde_json::json!({"stage":"prepare","proposal":exact})).await;
    assert_eq!(status, 200);
    let action = prepared["action"].clone();
    let execute = serde_json::json!({"stage":"execute","proposal":exact,"action":action});
    let proof = |password: &str| serde_json::json!({"stage":"password","proposal":exact,"action":action,"password":password,"totp":null});
    assert_ne!(post(execute.clone()).await.0, 200, "no proof");
    assert_eq!(post(proof("incorrect-password")).await.0, 422);
    assert_ne!(post(execute.clone()).await.0, 200, "wrong password");
    let password = std::str::from_utf8(&r.seed.credential.0).unwrap();
    assert_eq!(post(proof(password)).await.0, 200);
    let (status, committed) = post(execute.clone()).await;
    assert_eq!((status, &committed["state"]), (200, &"committed".into()));
    assert_ne!(post(execute).await.0, 200, "consumed once");
    let (_, after) = b.call(GET, path, None, None).await;
    assert!(after["hold"].is_null());
    assert_eq!(after["releases"][0]["actor"], r.seed.user.as_str());
    assert_eq!(
        b.call(GET, snapshot, None, None).await.1["recoveryRequired"],
        false
    );
    let other = "/api/control/v1/projects/project-b/restore-release";
    assert!(!b.call(GET, other, None, None).await.1["hold"].is_null());
    r.close().await;
}

#[tokio::test]
async fn browser_sse_cursor_cannot_be_substituted_between_authorized_projects() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    for _ in 0..12 {
        sqlx::query("INSERT INTO scheduler_events(project_id,request_id,kind,actor,recorded_at,payload) VALUES(?,?,'validate',?,?,'{}')")
            .bind(r.seed.project.as_str()).bind(new_id().unwrap()).bind(r.seed.user.as_str()).bind(r.seed.clock.load(Ordering::SeqCst)).execute(&r.seed.store.pool).await.unwrap();
    }
    let mut source = b
        .raw(GET, "/api/control/v1/projects/project-b/events", None, None)
        .await;
    assert_eq!(source.status(), 200);
    let frame = tokio::time::timeout(std::time::Duration::from_secs(3), source.chunk())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let text = std::str::from_utf8(&frame).unwrap();
    let cursor = text.lines().find_map(|s| s.strip_prefix("id: ")).unwrap();
    let cookie = b
        .cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    let replay = b
        .http
        .get(format!(
            "{}/api/control/v1/projects/project-a/events",
            r.base
        ))
        .header("origin", &r.base)
        .header("sec-fetch-site", "same-origin")
        .header("cookie", cookie)
        .header("last-event-id", cursor)
        .send()
        .await
        .unwrap();
    assert_ne!(
        replay.status(),
        200,
        "A project cursor is bound to its originating scope"
    );
    drop(source);
    drop(replay);
    r.close().await;
}

#[tokio::test]
async fn operational_browser_reads_real_candidates_publication_and_held_ledger() {
    let (seed, git) = crate::controller_keys::github_app::operational_browser_seed(false).await;
    let before = git.store.financial_snapshot(&git.project).await.unwrap();
    let fingerprint = seed.fingerprint.clone();
    let r = Running::from_seed(seed, None).await;
    let mut owner = Browser::new(&r);
    assert_eq!(owner.login(&r, false).await.0, 200);
    let path = format!(
        "/api/control/v1/projects/{}/snapshot",
        r.seed.project.as_str()
    );
    let (status, v) = owner.call(GET, &path, None, None).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["plan"]["fingerprint"], fingerprint);
    assert_eq!(v["attempts"].as_array().unwrap().len(), 2);
    assert_eq!(
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["accepted"] == true)
            .count(),
        1
    );
    assert_eq!(
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["published"] == true)
            .count(),
        1
    );
    assert!(
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["accepted"] == false
                && r["verification"] == "pending"
                && r["ref"].is_null())
    );
    assert_eq!(
        v["finance"]["reserved"],
        before.held.total().unwrap().minor_units().to_string()
    );
    assert!(v["connections"].as_array().unwrap().len() >= 3);
    assert_eq!(
        v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == "task-c")
            .unwrap()["status"],
        "blocked"
    );
    let text = v.to_string();
    for secret in [
        "pkcs8",
        "signing_key",
        "record_mac",
        "PRIVATE-CREDENTIAL",
        "webhook_secret",
    ] {
        assert!(!text.contains(secret));
    }
    let mut viewer = Browser::new(&r);
    assert_eq!(viewer.login(&r, true).await.0, 200);
    let (_, limited) = viewer.call(GET, &path, None, None).await;
    assert!(limited["finance"].is_null());
    assert_eq!(limited["connections"], serde_json::json!([]));
    for resource in [
        "approvals",
        "connections/model",
        "activity/finance",
        "activity/governance",
    ] {
        assert_eq!(
            viewer
                .call(
                    GET,
                    &format!(
                        "/api/control/v1/projects/{}/{resource}",
                        r.seed.project.as_str()
                    ),
                    None,
                    None
                )
                .await
                .0,
            403
        );
    }
    assert_eq!(
        git.store.financial_snapshot(&git.project).await.unwrap(),
        before
    );
    assert_eq!(git.count("task_attempts").await, 2);
    r.close().await;
}

async fn fresh_browser_budget(
    r: &Running,
    b: &mut Browser,
    proposal: &serde_json::Value,
) -> (String, String) {
    let csrf = b.session().await.1["csrf"].as_str().unwrap().to_owned();
    let path = format!(
        "/api/control/v1/projects/{}/budget",
        r.seed.project.as_str()
    );
    let (status, p) = b
        .call(
            POST,
            &path,
            Some(serde_json::json!({"stage":"prepare","proposal":proposal})),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200);
    let action = p["action"].as_str().unwrap().to_owned();
    let password = std::str::from_utf8(&r.seed.credential.0).unwrap();
    assert_eq!(b.call(POST, &path, Some(serde_json::json!({"stage":"password","proposal":proposal,"action":action,"password":password,"totp":null})), Some(&csrf)).await.0, 200);
    (csrf, action)
}
#[tokio::test]
async fn browser_budget_concurrency_single_use_exact_expiry_and_stale_payload() {
    for expire in [false, true] {
        let r = Running::new(false).await;
        let mut b = Browser::new(&r);
        assert_eq!(b.login(&r, false).await.0, 200);
        let proposal = serde_json::json!({"expectedVersion":1,"currency":"USD","previous":"20000","total":"25000","confirm":true});
        let (csrf, action) = fresh_browser_budget(&r, &mut b, &proposal).await;
        let path = "/api/control/v1/projects/project-a/budget";
        let mut wrong = proposal.clone();
        wrong["total"] = serde_json::json!("25001");
        assert_ne!(
            b.call(
                POST,
                path,
                Some(serde_json::json!({"stage":"execute","proposal":wrong,"action":action})),
                Some(&csrf)
            )
            .await
            .0,
            200
        );
        if expire {
            r.seed.clock.fetch_add(300, Ordering::SeqCst);
        }
        let command = serde_json::json!({"stage":"execute","proposal":proposal,"action":action});
        let mut tab = b.clone();
        let (a, c) = tokio::join!(
            b.call(POST, path, Some(command.clone()), Some(&csrf)),
            tab.call(POST, path, Some(command), Some(&csrf))
        );
        assert_eq!(
            usize::from(a.0 == 200) + usize::from(c.0 == 200),
            if expire { 0 } else { 1 }
        );
        let (_, state) = b
            .call(
                GET,
                "/api/control/v1/projects/project-a/snapshot",
                None,
                None,
            )
            .await;
        assert_eq!(state["finance"]["version"], if expire { 1 } else { 2 });
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM task_attempts")
                .fetch_one(&r.seed.store.pool)
                .await
                .unwrap(),
            0
        );
        r.close().await;
    }
}
#[tokio::test]
async fn browser_budget_requires_current_owner_csrf_confirmation_and_enrolled_factor() {
    let r = Running::new(true).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.1["state"], "factor_required");
    let preauth = b.initialize().await;
    let code = super::super::super::tests::code(
        r.seed.totp.as_ref().unwrap(),
        r.seed.clock.load(Ordering::SeqCst),
    )
    .0;
    assert_eq!(
        b.call(
            POST,
            "/api/control/v1/auth/factor",
            Some(serde_json::json!({"kind":"totp","code":code.as_str()})),
            Some(&preauth)
        )
        .await
        .0,
        200
    );
    let csrf = b.session().await.1["csrf"].as_str().unwrap().to_owned();
    let path = "/api/control/v1/projects/project-a/budget";
    let proposal = serde_json::json!({"expectedVersion":1,"currency":"USD","previous":"20000","total":"25000","confirm":true});
    let prepare = serde_json::json!({"stage":"prepare","proposal":proposal});
    assert_ne!(b.call(POST, path, Some(prepare.clone()), None).await.0, 200);
    let mut unconfirmed = prepare.clone();
    unconfirmed["proposal"]["confirm"] = serde_json::json!(false);
    assert_ne!(
        b.call(POST, path, Some(unconfirmed), Some(&csrf)).await.0,
        200
    );
    let mut viewer = Browser::new(&r);
    assert_eq!(viewer.login(&r, true).await.0, 200);
    let vc = viewer.session().await.1["csrf"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        viewer
            .call(POST, path, Some(prepare.clone()), Some(&vc))
            .await
            .0,
        403
    );
    let (_, p) = b.call(POST, path, Some(prepare), Some(&csrf)).await;
    let action = p["action"].as_str().unwrap();
    assert_eq!(p["totp"], true);
    assert_eq!(p["email"], false);
    let password = std::str::from_utf8(&r.seed.credential.0).unwrap();
    let proof = serde_json::json!({"stage":"password","proposal":proposal,"action":action,"password":password,"totp":null});
    assert_ne!(
        b.call(POST, path, Some(proof.clone()), Some(&csrf)).await.0,
        200
    );
    assert_eq!(b.call(POST,path,Some(serde_json::json!({"stage":"email","proposal":proposal,"action":action,"kind":"otp"})),Some(&csrf)).await.0,503);
    r.seed.clock.fetch_add(30, Ordering::SeqCst);
    let code = super::super::super::tests::code(
        r.seed.totp.as_ref().unwrap(),
        r.seed.clock.load(Ordering::SeqCst),
    )
    .0;
    let mut proof = proof;
    proof["totp"] = serde_json::json!(code.as_str());
    assert_eq!(b.call(POST, path, Some(proof), Some(&csrf)).await.0, 200);
    assert_eq!(
        b.call(
            POST,
            path,
            Some(serde_json::json!({"stage":"execute","proposal":proposal,"action":action})),
            Some(&csrf)
        )
        .await
        .0,
        200
    );
    r.close().await;
}
#[tokio::test]
async fn browser_budget_ignored_effect_rolls_back_and_lost_ack_is_read_only_recoverable() {
    let r = Running::new(false).await;
    let mut b = Browser::new(&r);
    assert_eq!(b.login(&r, false).await.0, 200);
    let proposal = serde_json::json!({"expectedVersion":1,"currency":"USD","previous":"20000","total":"25000","confirm":true});
    let (csrf, action) = fresh_browser_budget(&r, &mut b, &proposal).await;
    let path = "/api/control/v1/projects/project-a/budget";
    sqlx::query("CREATE TRIGGER ignore_browser_effect BEFORE INSERT ON human_owner_effects BEGIN SELECT RAISE(IGNORE); END").execute(&r.seed.store.pool).await.unwrap();
    let command = serde_json::json!({"stage":"execute","proposal":proposal,"action":action});
    assert_ne!(
        b.call(POST, path, Some(command.clone()), Some(&csrf))
            .await
            .0,
        200
    );
    let (_, before) = b
        .call(
            GET,
            "/api/control/v1/projects/project-a/snapshot",
            None,
            None,
        )
        .await;
    assert_eq!(before["finance"]["ceiling"], "20000");
    sqlx::query("DROP TRIGGER ignore_browser_effect")
        .execute(&r.seed.store.pool)
        .await
        .unwrap();
    // Commit succeeds; discard the response without inspecting its payload.
    let response = b.raw(POST, path, Some(command.clone()), Some(&csrf)).await;
    drop(response);
    let (status, receipt) = b.call(GET, &format!("{path}/{action}"), None, None).await;
    assert_eq!(status, 200);
    assert_eq!(receipt["state"], "committed");
    assert_ne!(b.call(POST, path, Some(command), Some(&csrf)).await.0, 200);
    let (_, after) = b
        .call(
            GET,
            "/api/control/v1/projects/project-a/snapshot",
            None,
            None,
        )
        .await;
    assert_eq!(after["finance"]["version"], 2);
    r.close().await;
}

#[tokio::test]
async fn browser_aws_account_consent_is_owner_only_exact_and_enrolls_nothing() {
    let r = Running::new(false).await;
    let enrollment = super::super::super::owner::tests::providers::infrastructure_draft_on(
        &r.seed.store,
        &r.server.auth.key,
        &r.seed.project,
        r.server.auth.now().unwrap(),
    )
    .await;
    consent_ceremony(
        &r,
        "/api/control/v1/projects/project-a/connections/aws/account",
        "enrollment",
        serde_json::to_value(&enrollment).unwrap(),
        &[
            "budget",
            "plan/activation",
            "connections/provider",
            "connections/github/repository",
        ],
        &[
            ("aws_account_consents", 1),
            ("aws_infrastructure_accounts", 0),
            ("aws_credential_uses", 0),
            ("aws_launch_requests", 0),
        ],
    )
    .await;
}
#[tokio::test]
async fn browser_git_repository_consent_is_owner_only_exact_and_contacts_no_remote() {
    use crate::controller_keys::{github_app::RepositoryBinding, secret_broker as broker};
    let r = Running::new(false).await;
    let reference = |record: &str| serde_json::json!({"connection":"github-connection","account":"installation-7","record":record,"version":1});
    let binding: RepositoryBinding = serde_json::from_value(serde_json::json!({
        "project":"project-a","app":123,"installation":7,"repository":99,
        "location":"synthetic/repository","source_branch":"main",
        "permissions":{"contents":"write","metadata":"read","pull_requests":"write"},
        "namespace":"RolvyaAttemptsV1","allowed_prefixes":["src/"],
        "signing_key":reference("github-app"),"webhook_secret":reference("github-webhook"),
        "expected_version":0,"valid_until":r.server.auth.now().unwrap()+3600,"enabled":true,
    }))
    .unwrap();
    for (record, purpose) in [
        (&binding.signing_key, "github-app-signing"),
        (&binding.webhook_secret, "github-webhook"),
    ] {
        let mut tx = r.seed.store.pool.begin().await.unwrap();
        broker::fixture_record(
            &mut tx,
            &r.server.auth.key,
            &record.scope(&r.seed.project, purpose).unwrap(),
            &broker::SecretValue::new(b"synthetic-git-record-never-used".to_vec()).unwrap(),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    consent_ceremony(
        &r,
        "/api/control/v1/projects/project-a/connections/github/repository",
        "binding",
        serde_json::to_value(&binding).unwrap(),
        &[
            "budget",
            "plan/activation",
            "connections/provider",
            "connections/aws/account",
        ],
        &[
            ("git_bindings", 1),
            ("git_credential_uses", 0),
            ("git_publications", 0),
        ],
    )
    .await;
}
/// Shared Owner consent ceremony: staged draft, refusals, exact action, recovery.
async fn consent_ceremony(
    r: &Running,
    path: &str,
    field: &str,
    draft: serde_json::Value,
    other_kinds: &[&str],
    effects: &[(&str, i64)],
) {
    let prepare = format!("{path}/prepare");
    let body = serde_json::json!({field:draft,"confirm":true});
    assert!(serde_json::to_vec(&body).unwrap().len() <= 4096);
    let mut anonymous = Browser::new(r);
    assert_eq!(
        anonymous
            .call(POST, &prepare, Some(body.clone()), None)
            .await
            .0,
        401
    );
    let mut viewer = Browser::new(r);
    assert_eq!(viewer.login(r, true).await.0, 200);
    let (_, s) = viewer.session().await;
    let viewer_csrf = s["csrf"].as_str().unwrap().to_owned();
    assert_eq!(
        viewer
            .call(POST, &prepare, Some(body.clone()), Some(&viewer_csrf))
            .await
            .0,
        403
    );
    let mut b = Browser::new(r);
    assert_eq!(b.login(r, false).await.0, 200);
    let (_, s) = b.session().await;
    let csrf = s["csrf"].as_str().unwrap().to_owned();
    // Unconfirmed and cross-project enrollments stage nothing.
    let mut unconfirmed = body.clone();
    unconfirmed["confirm"] = serde_json::json!(false);
    assert_eq!(
        b.call(POST, &prepare, Some(unconfirmed), Some(&csrf))
            .await
            .0,
        400
    );
    let mut foreign = body.clone();
    foreign[field]["project"] = serde_json::json!("project-b");
    assert_eq!(
        b.call(POST, &prepare, Some(foreign), Some(&csrf)).await.0,
        403
    );
    let (status, staged) = b.call(POST, &prepare, Some(body), Some(&csrf)).await;
    assert_eq!(status, 200, "{staged}");
    let proposal =
        serde_json::json!({"proposal":staged["proposal"],"digest":staged["digest"],"confirm":true});
    let step = |stage: &str, proposal: &serde_json::Value, action: Option<&str>| {
        let mut v = serde_json::json!({"stage":stage,"proposal":proposal});
        if let Some(a) = action {
            v["action"] = serde_json::json!(a);
        }
        v
    };
    // A Viewer cannot drive the Owner's staged proposal.
    assert_eq!(
        viewer
            .call(
                POST,
                path,
                Some(step("prepare", &proposal, None)),
                Some(&viewer_csrf)
            )
            .await
            .0,
        403
    );
    let mut substituted = proposal.clone();
    substituted["digest"] = serde_json::json!("f".repeat(64));
    assert_ne!(
        b.call(
            POST,
            path,
            Some(step("prepare", &substituted, None)),
            Some(&csrf)
        )
        .await
        .0,
        200
    );
    let (status, prepared) = b
        .call(
            POST,
            path,
            Some(step("prepare", &proposal, None)),
            Some(&csrf),
        )
        .await;
    assert_eq!(status, 200, "{prepared}");
    let action = prepared["action"].as_str().unwrap();
    let execute = step("execute", &proposal, Some(action));
    // No fresh proof, no consent.
    assert_ne!(
        b.call(POST, path, Some(execute.clone()), Some(&csrf))
            .await
            .0,
        200
    );
    // Another kind's ceremony cannot execute it (payload equality).
    assert_ne!(
        b.call(
            POST,
            "/api/control/v1/projects/project-a/connections/provider",
            Some(execute.clone()),
            Some(&csrf)
        )
        .await
        .0,
        200
    );
    let mut proof = step("password", &proposal, Some(action));
    proof["password"] = serde_json::json!(std::str::from_utf8(&r.seed.credential.0).unwrap());
    proof["totp"] = serde_json::Value::Null;
    assert_eq!(b.call(POST, path, Some(proof), Some(&csrf)).await.0, 200);
    let (status, done) = b.call(POST, path, Some(execute.clone()), Some(&csrf)).await;
    assert_eq!(status, 200, "{done}");
    assert_ne!(b.call(POST, path, Some(execute), Some(&csrf)).await.0, 200);
    // A lost acknowledgement is recoverable, only through this action's own kind.
    let (status, recorded) = b.call(GET, &format!("{path}/{action}"), None, None).await;
    assert_eq!(
        (status, recorded["state"].as_str()),
        (200, Some("committed"))
    );
    for other in other_kinds {
        let url = format!("/api/control/v1/projects/project-a/{other}/{action}");
        assert_ne!(b.call(GET, &url, None, None).await.0, 200, "{other}");
    }
    assert_eq!(
        viewer
            .call(GET, &format!("{path}/{action}"), None, None)
            .await
            .0,
        403
    );
    for (table, expected) in effects {
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(&r.seed.store.pool)
                .await
                .unwrap();
        assert_eq!(n, *expected, "{table}");
    }
}
