//! `docs/operations/model-trial.md`: two small coding tasks with a real model, without AWS.
//! The same scenario runs here against a local provider and, started by hand after a
//! separate approval, against the real one.
//!
//! Real are the provider, the account's key, the worker's loop over TLS, the permit, the
//! reservation and the separate verifier process. Made up are the Owner, the project, the
//! Git remote and the place where the worker runs. The database and its keys are deleted.
use super::*;
use crate::{
    controller_keys::{
        provider_accounts::access::fixture_model_check,
        worker_auth::https::proxy::{fixture_route, fixture_trial},
    },
    orchestration::coding::price::{self, CallSize},
};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const TASKS: [&str; 2] = ["task-a", "task-b"];

/// Goal and instructions that a model can follow with its three source tools.
pub(in crate::controller_keys::github_app::tests) fn model_goal(task: &str) -> (String, String) {
    let (goal, instructions) = if task == TASKS[0] {
        (
            "Change a Rust function, add a constant and remove an unused file",
            "In src/alpha.rs make alpha() return 11. Create src/added.rs with the public constant ADDED of type u8 and the value 4. Delete src/obsolete.rs.",
        )
    } else {
        (
            "Change a Rust function",
            "In src/beta.rs make beta() return 22. Keep its signature.",
        )
    };
    (goal.into(), instructions.into())
}
/// Compiles the result together with fixed tests, so any correct spelling passes.
pub(in crate::controller_keys::github_app::tests) fn model_command(task: &str) -> Vec<String> {
    static HARNESS: std::sync::OnceLock<(tempfile::TempDir, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    let (_, path) = HARNESS.get_or_init(|| {
        let root = tempfile::tempdir().unwrap();
        let (source, binary) = (root.path().join("harness.rs"), root.path().join("harness"));
        let which = std::process::Command::new("rustup")
            .args(["which", "rustc"])
            .output()
            .unwrap();
        let rustc = String::from_utf8(which.stdout).unwrap();
        let harness = r##"
fn main(){
 let task=std::env::args().nth(1).unwrap();
 let src=std::env::current_dir().unwrap().join("src");
 let (modules,test)=if task=="task-a"{
  assert!(!src.join("obsolete.rs").exists());
  (vec!["alpha","added"],"assert_eq!(alpha::alpha(),11);let n:u8=added::ADDED;assert_eq!(n,4);")
 }else{(vec!["beta"],"let n:u8=beta::beta();assert_eq!(n,22);")};
 assert_eq!(std::fs::read(src.join("shared.rs")).unwrap(),b"pub const SHARED:u8=3;\n");
 let out=std::env::temp_dir().join(format!("rolvya-model-trial-{}",std::process::id()));
 std::fs::create_dir(&out).unwrap();
 let mut text=String::new();
 for m in modules{text+=&format!("#[path={:?}] mod {m};\n",src.join(format!("{m}.rs")));}
 text+=&format!("#[test] fn solved(){{{test}}}\n");
 let (file,binary)=(out.join("solved.rs"),out.join("solved"));
 std::fs::write(&file,text).unwrap();
 let built=std::process::Command::new(__RUSTC__).env("PATH","/usr/bin:/bin").args(["--edition=2024","--test"]).arg(&file).arg("-o").arg(&binary).status().unwrap().success();
 let passed=built&&std::process::Command::new(&binary).status().unwrap().success();
 std::fs::remove_dir_all(out).unwrap();
 assert!(passed);
 println!("ROLVYA_COMPLETED_TEST {task}-test");
}
"##;
        std::fs::write(
            &source,
            harness.replace("__RUSTC__", &format!("{:?}", rustc.trim())),
        )
        .unwrap();
        let built = std::process::Command::new("rustc")
            .args(["--edition=2024", "-O"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap();
        assert!(built.success());
        (root, binary)
    });
    vec![path.to_str().unwrap().into(), task.into()]
}

/// Who answers the calls.
enum Model<'a> {
    /// Solves the task with fixed answers.
    Scripted,
    /// Gives this answer to every call.
    Fixed(u16, serde_json::Value),
    /// The real provider, with this key.
    Real(&'a [u8]),
}
/// Names and numbers of one task. No text of the model and no key.
#[derive(Debug, Serialize)]
struct Report {
    task: &'static str,
    end: String,
    accepted: bool,
    seconds: u64,
    /// Cents that the permit lost before the calls.
    reserved: i64,
    /// What the reported tokens cost at list price, in thousandths of a cent.
    listed_millicents: u64,
    answers: Vec<serde_json::Value>,
}
/// Cost of an answer at the list price, in thousandths of a cent, rounded up.
fn listed_millicents(answer: &serde_json::Value) -> u64 {
    let n = |name: &str| answer["usage"][name].as_u64().unwrap_or(0);
    let input = n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens");
    let line = price::LIST
        .iter()
        .find(|p| p.model == synthetic::LISTED_MODEL && input <= p.input_limit)
        .unwrap();
    (input * line.input as u64 + n("output_tokens") * line.output as u64).div_ceil(1000)
}
/// One task from its accepted lease to the decision.
async fn solve(task: usize, model: Model<'_>) -> Report {
    let key = match model {
        Model::Real(key) => Some(key),
        _ => None,
    };
    let f = Fixture::new_model_trial(key).await;
    let s = Session::begin(
        f,
        (MODEL_TRIAL, task),
        None,
        (true, false),
        None,
        Some(agent::MODEL_CALL_SECONDS as u64),
    )
    .await;
    let work = s.worker.work().clone();
    assert_eq!(work.binding.task.task_id.as_str(), TASKS[task]);
    let seen = fixture_trial(&s.server, &work, key.is_some());
    let local = match model {
        Model::Scripted => Some(agent::fixture::proxy_provider(&work, Adapter::AnthropicApi).await),
        Model::Fixed(status, body) => {
            Some(agent::fixture::proxy_response(body.to_string(), status, None).await)
        }
        Model::Real(_) => None,
    };
    let provider = local.map(|(endpoint, running, _)| {
        fixture_route(&s.server, &work, endpoint);
        running
    });
    s.grant(TRIAL_CENTS).await;

    // The controller's clock follows the real one while the model works.
    let (clock, from, started) = (s.f.clock.clone(), s.f.clock.now().unwrap(), Instant::now());
    let ticking = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let _ = clock.advance_to(from + started.elapsed().as_secs() as i64);
        }
    });
    let workspace = tempfile::tempdir().unwrap();
    let Session {
        url,
        ca,
        f,
        server: _server,
        lease,
        worker,
        stop,
        serving,
    } = s;
    let end = task::finish(worker, workspace.path(), from).await;
    let seconds = started.elapsed().as_secs();
    ticking.abort();
    let _ = ticking.await;

    let submitted = end == Ok(task::TaskEnd::Submitted);
    let accepted = submitted && verify(&f, &lease, &url, &ca).await;
    assert_eq!(f.count("task_acceptances").await, i64::from(accepted));
    let reserved = sqlx::query_scalar("SELECT coalesce(sum(maximum),0) FROM model_permit_calls")
        .fetch_one(&f.store.pool)
        .await
        .unwrap();
    let _ = stop.send(());
    serving.await.unwrap();
    if let Some(p) = provider {
        p.abort();
    }
    let answers = seen.all();
    Report {
        task: TASKS[task],
        end: format!("{end:?}"),
        accepted,
        seconds,
        reserved,
        listed_millicents: answers.iter().map(listed_millicents).sum(),
        answers,
    }
}
/// A separate process checks the result; only its signed report leads to acceptance.
async fn verify(f: &Fixture, lease: &LeaseRef, url: &str, ca: &[u8]) -> bool {
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let key = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
    let pair = Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap();
    let command = &f.contexts[&lease.task.task_id].verification.commands[0][0];
    let executable = commitment_bytes(&std::fs::read(command).unwrap());
    let grant =
        f.co.fixture_verifier_execution(
            lease,
            "private-offline-verifier-model-trial".into(),
            commitment(&[(command.clone(), executable)]).unwrap(),
            pair.public_key().as_ref().to_vec(),
            &f.policy,
            f.clock.now().unwrap(),
        )
        .await
        .unwrap();
    let mut verifier = super::execution::Process::new(
        "verifier",
        json!({"ca":ca,"url":url,"now":f.clock.now().unwrap(),
            "execution":grant.execution,"pkcs":key.as_ref()}),
    )
    .await;
    let report = verifier.recv().await;
    if report["passed"] != true {
        return false;
    }
    let completed = report["completed_at"].as_i64().unwrap();
    let now = completed.max(f.clock.now().unwrap());
    f.clock.advance_to(now).unwrap();
    verifier.send(&json!({"submit":true})).await;
    verifier.recv().await;
    verifier.finish().await;
    f.coding_accept(lease).await;
    true
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_model_trial_passes_with_a_local_provider() {
    for task in 0..TASKS.len() {
        let r = solve(task, Model::Scripted).await;
        assert!(r.accepted, "{r:?}");
        assert_eq!((r.answers.len(), r.reserved), (3, 3));
        // Three answers of 40 input and 12 output tokens: 3 * (400 + 600) / 1000.
        assert_eq!(r.listed_millicents, 3);
        assert_eq!(r.answers[2]["stop"], "end_turn");
        assert_eq!(r.answers[0]["blocks"][0][1], "read_file");
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_model_trial_says_why_and_accepts_nothing() {
    let text = "Your credit balance is too low to access the API.";
    let refused = json!({"type":"error","error":{"type":"invalid_request_error","message":text}});
    let r = solve(0, Model::Fixed(400, refused)).await;
    assert_eq!((r.end.as_str(), r.accepted), ("Ok(Reported(Quota))", false));
    assert_eq!((r.answers.len(), r.reserved), (1, 1));
    assert_eq!(r.answers[0]["message"], text);

    // The model ends without any change: nothing correct can be accepted.
    let idle = json!({"id":"one","model":synthetic::LISTED_MODEL,"type":"message",
        "role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"a secret thought"}],
        "usage":{"input_tokens":40,"output_tokens":12}});
    let r = solve(1, Model::Fixed(200, idle)).await;
    assert!(!r.accepted, "{r:?}");
    assert!(!serde_json::to_string(&r).unwrap().contains("thought"));
}
#[test]
fn the_model_trial_cannot_reserve_more_than_the_stated_total() {
    // Every call of a task with the largest request that its eighth call can have.
    let price = price::LIST[0].valid(0, 60).unwrap();
    let size = CallSize {
        request_bytes: 24 * 1024,
        earlier_output: 7 * u64::from(price::MAX_OUTPUT_TOKENS),
    };
    let usd = rolvya_domain::money::Currency::new("USD").unwrap();
    let most = price.maximum("anthropic", synthetic::LISTED_MODEL, size, usd, 1);
    assert!(most.unwrap() <= 2);
    // The permit of each task ends at this amount, whatever the calls are.
    assert_eq!(TRIAL_CENTS * TASKS.len() as i64, 16);
}
#[tokio::test]
async fn the_free_check_asks_for_exactly_the_trial_model() {
    let key = "sk-ant-synthetic-key-0123456789abcdefghijklmnop";
    let model = synthetic::LISTED_MODEL;
    let (endpoint, provider, count) =
        agent::fixture::models_provider(key, &[(model, 200, json!({"type":"model","id":model}))])
            .await;
    let check = |key: &'static str| fixture_model_check(key.as_bytes(), model, Some(&endpoint));
    assert!(check(key).await.is_ok());
    assert!(check("sk-ant-other").await.is_err());
    assert_eq!(count.load(Ordering::SeqCst), 2);
    provider.abort();
}

/// The key from standard input. It is never an argument, a variable or part of a message.
fn key_from_stdin() -> Zeroizing<Vec<u8>> {
    let mut raw = Zeroizing::new(Vec::with_capacity(1024));
    let mut limited = std::io::Read::take(std::io::stdin(), 1024);
    std::io::Read::read_to_end(&mut limited, &mut raw).unwrap();
    let key = crate::controller_keys::operations::api_key(&raw);
    Zeroizing::new(key.expect("the input is not an ordinary API key").to_vec())
}
/// Sends one free request to the real provider.
#[tokio::test]
#[ignore = "contacts the real provider"]
async fn live_model_check() {
    let key = key_from_stdin();
    let checked = fixture_model_check(&key, synthetic::LISTED_MODEL, None).await;
    println!(
        "{}",
        json!({"model":synthetic::LISTED_MODEL,"check":format!("{checked:?}")})
    );
    assert!(checked.is_ok());
}
/// The paid run. It needs its own approval of the Owner; see `docs/operations/model-trial.md`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "calls a real model and costs money"]
async fn live_model_trial() {
    let key = key_from_stdin();
    fixture_model_check(&key, synthetic::LISTED_MODEL, None)
        .await
        .expect("the free check of key and model");
    let mut accepted = 0;
    for task in 0..TASKS.len() {
        let report = solve(task, Model::Real(&key)).await;
        println!("{}", serde_json::to_string(&report).unwrap());
        // A second task would only repeat a failure and its cost.
        assert!(report.accepted, "the trial stops after this task");
        accepted += 1;
    }
    println!("{}", json!({"passed":true,"accepted":accepted}));
}
