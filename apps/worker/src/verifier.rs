//! The program of a verifier container. The launch record allows exactly this command:
//! `/opt/rolvya/verifier --policy <sha256> --executables <sha256>`.
//! It also starts each verification command, confined, as a child of itself.
use rolvya_domain::worker::Digest;
use rolvya_persistence_sqlite::controller_keys::worker_auth::{https::confine, task};
use std::{ffi::OsString, process::ExitCode};

/// One line per run for the container log: fixed words, no identifier, address or secret.
fn report(state: &str, reason: Option<String>) {
    println!(
        "{}",
        serde_json::json!({"schema":1,"event":"coding_verifier","state":state,"reason":reason})
    );
}
fn command(args: &[OsString]) -> Option<(Digest, Digest)> {
    let [policy_flag, policy, executables_flag, executables] = args else {
        return None;
    };
    if policy_flag != "--policy" || executables_flag != "--executables" {
        return None;
    }
    let digest = |v: &OsString| Digest::new(v.to_str()?).ok();
    Some((digest(policy)?, digest(executables)?))
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = confine::dispatch(&args) {
        return code;
    }
    let Some((policy, executables)) = command(&args) else {
        eprintln!("usage: verifier --policy <sha256> --executables <sha256>");
        return ExitCode::from(2);
    };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        report("stopped", Some("Runtime".into()));
        return ExitCode::from(3);
    };
    match runtime.block_on(task::verify(policy, executables)) {
        Ok(()) => {
            report("submitted", None);
            ExitCode::SUCCESS
        }
        Err(e) => {
            report("stopped", Some(format!("{e:?}")));
            ExitCode::from(e.exit_code())
        }
    }
}
