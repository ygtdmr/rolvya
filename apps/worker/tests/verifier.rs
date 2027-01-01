//! The real verifier program outside a task, and the way it starts commands.
use std::{
    io::ErrorKind,
    os::unix::net::UnixStream,
    process::{Command, Output},
};

const PROGRAM: &str = env!("CARGO_BIN_EXE_rolvya-coding-verifier");
const MARKER: &str = "ROLVYA_CONFINED_CHILD";

fn verifier(args: &[&str], env: &[(&str, &str)]) -> Output {
    Command::new(PROGRAM)
        .args(args)
        .env_clear()
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

#[test]
fn only_the_command_of_the_launch_record_is_accepted() {
    let digest = "a".repeat(64);
    for args in [
        &[][..],
        &["--policy", &digest],
        &["--executables", &digest, "--policy", &digest],
        &["--policy", &digest, "--executables", "b"],
        &["--policy", &digest, "--executables", &digest, "--help"],
        &["--confined"],
    ] {
        let out = verifier(args, &[]);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
    }
}

/// Reaching the bootstrap also proves that this system confines commands: the program
/// tries that first and would stop with `Unconfined`.
#[test]
fn a_process_that_is_not_a_task_stops_with_one_reason_and_no_value() {
    let digest = "a".repeat(64);
    let command = ["--policy", &digest, "--executables", &digest];
    const ROLE: (&str, &str) = (
        "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
        "/v2/credentials/private-marker",
    );
    for (env, reason, code) in [
        (&[][..], "UnverifiedControllerAuthority", 43),
        (&[ROLE], "TaskNotVisible", 46),
    ] {
        let out = verifier(&command, env);
        assert_eq!(out.status.code(), Some(code), "{env:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(text.lines().count(), 1);
        let line: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(line["event"], "coding_verifier");
        assert_eq!(line["state"], "stopped");
        assert_eq!(line["reason"], format!("Bootstrap({reason})"));
        assert!(!text.contains("private-marker") && out.stderr.is_empty());
    }
}

/// What code under verification sees. Runs only as the child of the test below.
#[test]
fn confined_child() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    let denied = |e: std::io::Error| assert_eq!(e.kind(), ErrorKind::PermissionDenied, "{e}");
    // Neither this host, nor the address of a task's credentials, nor the internet.
    for address in ["127.0.0.1:1", "169.254.170.2:80", "192.0.2.1:443"] {
        denied(std::net::TcpStream::connect(address).unwrap_err());
    }
    denied(std::net::UdpSocket::bind("0.0.0.0:0").unwrap_err());
    // Ordinary work goes on, also between processes and in further children.
    UnixStream::pair().unwrap();
    let nested = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "confined_grandchild", "--nocapture"])
        .status()
        .unwrap();
    assert!(nested.success());
}
#[test]
fn confined_grandchild() {
    if std::env::var_os(MARKER).is_some() {
        let e = std::net::TcpListener::bind("127.0.0.1:0").unwrap_err();
        assert_eq!(e.kind(), ErrorKind::PermissionDenied);
    }
}

#[test]
fn a_command_starts_without_network_and_keeps_its_exit_code() {
    let this = std::env::current_exe().unwrap();
    let child = ["--exact", "confined_child", "--nocapture"];
    let run = |program: Option<&str>| {
        let mut command = match program {
            Some(v) => {
                let mut c = Command::new(v);
                c.arg("--confined").arg(&this);
                c
            }
            None => Command::new(&this),
        };
        command.args(child).env(MARKER, "1").output().unwrap()
    };
    let out = run(Some(PROGRAM));
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8(out.stdout).unwrap().contains("1 passed"));
    // The same child without the program fails, so the checks above mean something.
    assert!(!run(None).status.success());

    let shell = |script: &str| verifier(&["--confined", "/usr/bin/dash", "-c", script], &[]);
    assert_eq!(shell("exit 7").status.code(), Some(7));
    assert_eq!(shell("echo done").stdout, b"done\n");
    let missing = verifier(&["--confined", "/nonexistent"], &[]);
    assert_eq!(missing.status.code(), Some(126));
}

/// The probe reports a verifier whose environment is readable: this test process has
/// not closed itself, so the probe must fail although the network is refused.
#[test]
fn the_probe_fails_when_the_verifier_can_be_read() {
    let out = verifier(&["--confined", PROGRAM, "--confined-probe"], &[]);
    assert_eq!(out.status.code(), Some(1));
}
