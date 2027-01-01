//! The program of a worker container. The launch record allows exactly this command:
//! `rolvya-coding-worker --provider-proxy`.
use rolvya_persistence_sqlite::controller_keys::worker_auth::task::{self, TaskEnd};
use std::process::ExitCode;

/// One line per run for the container log: fixed words, no identifier, address or secret.
fn report(state: &str, reason: Option<String>) {
    println!(
        "{}",
        serde_json::json!({"schema":1,"event":"coding_worker","state":state,"reason":reason})
    );
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    if !std::env::args().skip(1).eq(["--provider-proxy"]) {
        eprintln!("usage: rolvya-coding-worker --provider-proxy");
        return ExitCode::from(2);
    }
    match task::run().await {
        Ok(TaskEnd::Submitted) => {
            report("submitted", None);
            ExitCode::SUCCESS
        }
        Ok(TaskEnd::Reported(e)) => {
            report("failed", Some(format!("{e:?}")));
            ExitCode::from(TaskEnd::Reported(e).exit_code())
        }
        Err(e) => {
            report("stopped", Some(format!("{e:?}")));
            ExitCode::from(e.exit_code())
        }
    }
}
