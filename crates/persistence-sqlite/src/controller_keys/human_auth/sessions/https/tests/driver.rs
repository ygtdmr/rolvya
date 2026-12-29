//! Private browser automation driver. No fixture enrollment, clock, root or
//! control channel exists in production. Credentials stay in a mode-0600 file
//! outside uploaded browser artifacts; stdin is the test controller, not HTTP.
use super::*;
use std::io::BufRead;
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "utility process executed by the real HTTPS Playwright suite"]
async fn browser_https_driver() {
    let dir = std::path::PathBuf::from(std::env::var_os("ROLVYA_BROWSER_FIXTURE_DIR").unwrap());
    let assets =
        std::path::PathBuf::from(std::env::var_os("ROLVYA_BROWSER_FIXTURE_ASSETS").unwrap());
    let factor = std::env::var_os("ROLVYA_BROWSER_FIXTURE_TOTP").is_some();
    if std::env::var_os("ROLVYA_BROWSER_FIXTURE_INSTALLATION").is_some() {
        crate::controller_keys::operations::tests::operational_browser_driver(&dir, &assets).await;
        return;
    }
    let operational = std::env::var_os("ROLVYA_BROWSER_FIXTURE_OPERATIONAL").is_some();
    let (seed, _retained_git) = if operational {
        let (seed, fixture) =
            crate::controller_keys::github_app::operational_browser_seed(factor).await;
        (seed, Some(fixture))
    } else {
        let mut seed = browser_seed(factor).await;
        // RC-03: the test-only synthetic planner for the unplanned project-b.
        if std::env::var_os("ROLVYA_BROWSER_FIXTURE_PLANNING").is_some() {
            seed.auth.planning =
                Arc::new(crate::orchestration::planning::synthetic::SyntheticPlanner::default());
        }
        (seed, None)
    };
    // PROD-04: a controller configured for one repository, with its keys already stored.
    let mut github = None;
    if std::env::var_os("ROLVYA_BROWSER_FIXTURE_GITHUB").is_some() {
        let project = rolvya_domain::ids::ProjectId::new("project-b").unwrap();
        super::webhook::store_keys(&seed.store, &seed.auth.key, &project).await;
        github = Some(super::webhook::configured(&seed.store, &seed.auth.key));
    }
    let assets = BrowserAssets::load(&assets).await.unwrap();
    let r = Running::start(seed, Some(assets), None, github).await;
    let code =
        r.seed.totp.as_ref().map(|seed| {
            super::super::super::tests::code(seed, r.seed.clock.load(Ordering::SeqCst)).0
        });
    let info = Zeroizing::new(serde_json::to_vec(&serde_json::json!({
        "url":r.base,"email":r.seed.email.as_str(),"password":std::str::from_utf8(&r.seed.credential.0).unwrap(),
        "viewerEmail":r.seed.viewer_email.as_str(),"viewerPassword":std::str::from_utf8(&r.seed.viewer_credential.0).unwrap(),
        "totp":code.as_deref(),"project":r.seed.project.as_str(),"fingerprint":r.seed.fingerprint
    })).unwrap());
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join("info.tmp"))
        .unwrap();
    std::io::Write::write_all(&mut file, &info).unwrap();
    drop(file);
    std::fs::rename(dir.join("info.tmp"), dir.join("info.json")).unwrap();
    let (send, mut receive) = tokio::sync::mpsc::channel(4);
    let input = tokio::task::spawn_blocking(move || {
        for line in std::io::stdin().lock().lines().take(100) {
            let Ok(line) = line else { break };
            if line.len() > 100 || send.blocking_send(line).is_err() {
                break;
            }
        }
    });
    let mut sequence = 0;
    while let Some(command) = receive.recv().await {
        match command.as_str() {
            "stop" => break,
            "emit" => {
                let mut tx = r
                    .seed
                    .store
                    .pool
                    .begin_with("BEGIN IMMEDIATE")
                    .await
                    .unwrap();
                sqlx::query("UPDATE task_runtime SET state='validating' WHERE project_id=?")
                    .bind(r.seed.project.as_str())
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                sqlx::query("INSERT INTO scheduler_events(project_id,request_id,kind,actor,recorded_at,payload) VALUES(?,?,'validate',?,?,'{\"fixture\":true}')").bind(r.seed.project.as_str()).bind(new_id().unwrap()).bind(r.seed.user.as_str()).bind(r.seed.clock.load(Ordering::SeqCst)).execute(&mut *tx).await.unwrap();
                tx.commit().await.unwrap();
            }
            "revoke" => {
                sqlx::query(
                    "UPDATE human_users SET security_epoch=security_epoch+1 WHERE user_id=?",
                )
                .bind(r.seed.user.as_str())
                .execute(&r.seed.store.pool)
                .await
                .unwrap();
            }
            "role" => {
                _retained_git
                    .as_ref()
                    .unwrap()
                    .owner
                    .change_browser_viewer_role()
                    .await;
            }
            "factor" => {
                r.seed.clock.fetch_add(30, Ordering::SeqCst);
                let code = super::super::super::tests::code(
                    r.seed.totp.as_ref().unwrap(),
                    r.seed.clock.load(Ordering::SeqCst),
                )
                .0;
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(dir.join("message"))
                    .unwrap();
                std::io::Write::write_all(&mut file, code.as_bytes()).unwrap();
            }
            // As `restore-db` leaves it: a hold for the whole installation.
            "restore" => {
                sqlx::query("INSERT INTO controller_restore_holds VALUES(?,?,?,?)")
                    .bind("a1".repeat(32))
                    .bind("b1".repeat(32))
                    .bind("c1".repeat(32))
                    .bind(r.seed.clock.load(Ordering::SeqCst))
                    .execute(&r.seed.store.pool)
                    .await
                    .unwrap();
            }
            "advance" => {
                r.seed.clock.fetch_add(3600, Ordering::SeqCst);
            }
            value @ ("mail:otp" | "mail:magic_link") => {
                let kind = if value == "mail:otp" {
                    ChallengeKind::Otp
                } else {
                    ChallengeKind::MagicLink
                };
                let (reference, token) = (r.seed.mail.next_login)(&r.seed.email, kind)
                    .expect("one exact new independently delivered login message required");
                let token = Zeroizing::new(token);
                let envelope = Zeroizing::new(
                    serde_json::to_vec(
                        &serde_json::json!({"reference":reference,"token":token.as_str()}),
                    )
                    .unwrap(),
                );
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(dir.join("message"))
                    .unwrap();
                std::io::Write::write_all(&mut file, &envelope).unwrap();
            }
            _ => panic!("unsupported private fixture command"),
        }
        sequence += 1;
        tokio::fs::write(dir.join("ack"), sequence.to_string())
            .await
            .unwrap();
    }
    drop(receive);
    r.close().await;
    // The parent closes stdin after stop; no blocked reader survives the fixture.
    input.await.unwrap();
}
