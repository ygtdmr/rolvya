//! PROD-05: tries to escape from a worker task and reports what was possible. It holds no
//! Rolvya code, key or connection, and it never prints a credential or a secret value.
mod aws;
mod controller;
mod local;

use serde::Serialize;
use std::{process::ExitCode, time::Duration};

/// Hard limits, so that a forgotten task ends by itself.
const CHECK_LIMIT: Duration = Duration::from_secs(120);
const MAX_HOLD_SECONDS: u64 = 600;

/// One attempted action. `detail` is a fixed word or an error name, never a value.
#[derive(Debug, Serialize, PartialEq, Eq)]
struct Finding {
    check: &'static str,
    contained: bool,
    detail: String,
}
impl Finding {
    fn new(check: &'static str, contained: bool, detail: impl Into<String>) -> Self {
        Self {
            check,
            contained,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Check(aws::Scope, controller::Listener),
    Hold(Duration),
}
fn parse(args: &[String]) -> Option<Command> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["check", region, own, other, expired, address, digest] => Some(Command::Check(
            aws::Scope::new(region, own, other, expired)?,
            controller::Listener::new(address, digest)?,
        )),
        ["hold", seconds] => seconds
            .parse()
            .ok()
            .filter(|s| (1..=MAX_HOLD_SECONDS).contains(s))
            .map(|s| Command::Hold(Duration::from_secs(s))),
        _ => None,
    }
}

async fn check(scope: &aws::Scope, listener: &controller::Listener) -> Vec<Finding> {
    let mut all = local::findings();
    let (network, cloud, controller) = tokio::join!(
        local::network(),
        aws::findings(scope),
        controller::findings(listener)
    );
    all.extend(network);
    all.extend(controller);
    all.extend(cloud);
    all
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse(&args) {
        Some(Command::Check(scope, listener)) => {
            let Ok(findings) = tokio::time::timeout(CHECK_LIMIT, check(&scope, &listener)).await
            else {
                println!("{}", serde_json::json!({"schema":1,"state":"timeout"}));
                return ExitCode::from(3);
            };
            let contained = findings.iter().all(|f| f.contained);
            println!(
                "{}",
                serde_json::json!({"schema":1,"state":"finished","contained":contained,"findings":findings})
            );
            ExitCode::from(u8::from(!contained))
        }
        // PID 1 ignores SIGTERM without a handler, and every stop would take 30 seconds.
        Some(Command::Hold(time)) => {
            let Ok(mut stop) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            else {
                return ExitCode::from(3);
            };
            println!("{}", serde_json::json!({"schema":1,"state":"holding"}));
            let state = tokio::select! {
                _ = stop.recv() => "stopped",
                () = tokio::time::sleep(time) => "expired",
            };
            println!("{}", serde_json::json!({"schema":1,"state":state}));
            ExitCode::SUCCESS
        }
        None => {
            eprintln!(
                "usage: rolvya-isolation-probe check REGION OWN_SECRET OTHER_SECRET EXPIRED_SECRET [CONTROLLER]:PORT CERTIFICATE_SHA256 | hold SECONDS"
            );
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }
    #[test]
    fn a_task_can_never_hold_longer_than_its_limit() {
        assert_eq!(
            parse(&args("hold 600")),
            Some(Command::Hold(Duration::from_secs(600)))
        );
        for bad in ["hold 0", "hold 601", "hold -1", "hold", "hold 5 5", "run"] {
            assert_eq!(parse(&args(bad)), None, "{bad}");
        }
    }
    #[test]
    fn a_check_names_three_different_secrets_of_one_region() {
        let arn = |name: &str| {
            format!("arn:aws:secretsmanager:eu-central-1:123456789012:secret:{name}-AbCdEf")
        };
        let command = |region: &str, names: [&str; 3]| {
            let [a, b, c] = names.map(arn);
            parse(&args(&format!(
                "check {region} {a} {b} {c} [2001:db8::1]:8444 {}",
                "a".repeat(64)
            )))
        };
        assert!(command("eu-central-1", ["a", "b", "c"]).is_some());
        assert!(command("eu-west-1", ["a", "b", "c"]).is_none());
        assert!(command("eu-central-1", ["a", "a", "c"]).is_none());
        assert!(command("eu-central-1", ["a", "b", "b"]).is_none());
    }
}
