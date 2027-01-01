//! The real program outside a task: it must stop before any network request.
use std::process::{Command, Output};

fn worker(args: &[&str], env: &[(&str, &str)]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rolvya-coding-worker"))
        .args(args)
        .env_clear()
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

#[test]
fn only_the_command_of_the_launch_record_is_accepted() {
    for args in [
        &[][..],
        &["--provider-proxy", "--controller=https://other.example/"],
        &["--help"],
    ] {
        let out = worker(args, &[]);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn a_process_that_is_not_a_task_stops_with_one_reason_and_no_value() {
    const ROLE: (&str, &str) = (
        "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
        "/v2/credentials/private-marker",
    );
    const METADATA: &str = "ECS_CONTAINER_METADATA_URI_V4";
    for (env, reason, code) in [
        (&[][..], "UnverifiedControllerAuthority", 43),
        (
            &[ROLE, ("AWS_PROFILE", "private-marker")],
            "UnverifiedControllerAuthority",
            43,
        ),
        (&[ROLE], "TaskNotVisible", 46),
        (
            &[ROLE, (METADATA, "http://private-marker.invalid/v4/x")],
            "ScopeMismatch",
            45,
        ),
    ] {
        let out = worker(&["--provider-proxy"], env);
        assert_eq!(out.status.code(), Some(code), "{env:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(text.lines().count(), 1);
        let line: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(line["state"], "stopped");
        assert_eq!(line["reason"], format!("Bootstrap({reason})"));
        assert!(!text.contains("private-marker") && out.stderr.is_empty());
    }
}
