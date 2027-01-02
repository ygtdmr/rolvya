use super::*;
use crate::controller_keys::provider_accounts::ModelAccess;
use crate::controller_keys::secret_broker::{github_intake::stored_fixture, model_intake};

const KEY: &str = "sk-ant-synthetic-key-0123456789abcdefghijklmnop";

fn access() -> ModelAccess {
    ModelAccess {
        provider: "anthropic".into(),
        account: "main".into(),
        models: vec!["claude-haiku-5-5".into()],
    }
}
async fn host() -> (Fixture, crate::ProjectId) {
    let mut f = Fixture::new().await;
    f.initialize().await;
    let project = crate::ProjectId::new("project-g").unwrap();
    f.op.store
        .create_project(&project, &crate::PrincipalId::new("legacy-owner").unwrap())
        .await
        .unwrap();
    f.op.config.model = Some(access());
    (f, project)
}
fn request(f: &Fixture, id: &str, key: &[u8], replace: Option<u64>) -> ModelKeyIntake {
    let path = f.root.path().join(format!("config/{id}"));
    write_private(&path, key);
    ModelKeyIntake {
        project: "project-g".into(),
        request: id.into(),
        key_file: path,
        replace,
    }
}
async fn stored(f: &Fixture, project: &crate::ProjectId, version: u64) -> Vec<u8> {
    let key = f.op.bootstrap.load_existing().await.unwrap();
    let mut c = f.op.store.pool.acquire().await.unwrap();
    let scope = model_intake::scope(project, "anthropic", "main").unwrap();
    stored_fixture(&mut c, &key, &scope, version).await
}
async fn versions(f: &Fixture) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM secret_versions")
        .fetch_one(&f.op.store.pool)
        .await
        .unwrap()
}
#[tokio::test]
async fn model_key_intake_encrypts_replays_and_replaces_exact_versions() {
    let (f, project) = host().await;
    let r = request(&f, "intake-1", format!("{KEY}\n").as_bytes(), None);
    let reference = f.op.model_key_intake(&r).await.unwrap();
    assert_eq!(
        serde_json::to_value(&reference).unwrap(),
        serde_json::json!({"provider":"anthropic","account":"main","version":1})
    );
    assert_eq!(stored(&f, &project, 1).await, KEY.as_bytes());
    assert_eq!(
        f.op.model_key_intake(&r).await.unwrap(),
        reference,
        "replay"
    );
    assert_eq!(versions(&f).await, 1);
    let second = KEY.replace("synthetic", "different");
    let fresh = request(&f, "intake-2", second.as_bytes(), None);
    assert!(
        f.op.model_key_intake(&fresh).await.is_err(),
        "a stored key is replaced only on request"
    );
    let stale = request(&f, "intake-3", second.as_bytes(), Some(2));
    assert!(f.op.model_key_intake(&stale).await.is_err());
    let replace = request(&f, "intake-4", second.as_bytes(), Some(1));
    assert_eq!(f.op.model_key_intake(&replace).await.unwrap().version, 2);
    assert_eq!(stored(&f, &project, 2).await, second.as_bytes());
    // No plaintext reaches the database files.
    for entry in std::fs::read_dir(f.op.config.database.parent().unwrap()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let bytes = std::fs::read(path).unwrap();
            assert!(!bytes.windows(20).any(|w| w == &KEY.as_bytes()[..20]));
        }
    }
}
#[tokio::test]
async fn model_key_intake_refuses_other_keys_unsafe_files_and_an_unnamed_account() {
    let (mut f, _) = host().await;
    let long = format!("sk-ant-{}", "a".repeat(300));
    for (n, bad) in [
        "",
        "sk-ant-short",
        "sk-proj-synthetic-key-0123456789abcdefghijklmnop",
        "sk-ant-admin01-synthetic-key-0123456789abcdefghij",
        "sk-ant-synthetic key-0123456789abcdefghijklmnop",
        "sk-ant-synthetic-key-0123456789abcdefghijklmnop\n\n",
        "ANTHROPIC_API_KEY=sk-ant-synthetic-key-0123456789abcdef",
        long.as_str(),
    ]
    .into_iter()
    .enumerate()
    {
        let r = request(&f, &format!("bad-{n}"), bad.as_bytes(), None);
        assert!(f.op.model_key_intake(&r).await.is_err(), "case {n}");
    }
    let r = request(&f, "readable", KEY.as_bytes(), None);
    std::fs::set_permissions(&r.key_file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(f.op.model_key_intake(&r).await.is_err());
    let good = request(&f, "good", KEY.as_bytes(), None);
    f.op.config.model = None;
    assert!(f.op.model_key_intake(&good).await.is_err());
    assert_eq!(versions(&f).await, 0);
}
#[tokio::test]
async fn controller_configuration_refuses_an_unknown_model_account() {
    let mut f = Fixture::new().await;
    let text = r#"{"provider":"anthropic","account":"main","models":["claude-haiku-5-5"]}"#;
    f.config.model = Some(serde_json::from_str(text).unwrap());
    f.config.validate().unwrap();
    f.config.model.as_mut().unwrap().models = vec!["claude-unknown".into()];
    assert!(f.config.validate().is_err());
    let extra = text.replace("\"account\"", "\"key\":\"x\",\"account\"");
    assert!(serde_json::from_str::<ModelAccess>(&extra).is_err());
}
#[test]
fn model_account_configuration_names_only_listed_models_of_the_supported_provider() {
    access().validate().unwrap();
    for change in 0..8 {
        let mut a = access();
        match change {
            0 => a.provider = "openai".into(),
            1 => a.account = String::new(),
            2 => a.account = "a".repeat(41),
            3 => a.account = "Main account".into(),
            4 => a.models.clear(),
            5 => a.models.push("claude-haiku-5-5".into()),
            6 => a.models = vec!["claude-unknown".into()],
            _ => a.models = (0..9).map(|n| format!("m{n}")).collect(),
        }
        assert!(a.validate().is_err(), "{change}");
    }
}
