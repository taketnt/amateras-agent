use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn replay_without_credentials() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_amateras"))
        .env_clear()
        .args(["chat", "Review"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(include_bytes!("../examples/replies.jsonl"))
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let lines: Vec<serde_json::Value> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[1]["messages"][2]["tool_call_id"], "task1");
    assert_eq!(lines[2]["answer"], "Review started.");
}

#[test]
fn no_provider_fallback_on_eof() {
    let output = Command::new(env!("CARGO_BIN_EXE_amateras"))
        .args(["chat", "Review"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("missing or oversized response"));
}

#[test]
fn edition_and_profile_match_build() {
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_amateras"))
            .args(args)
            .output()
            .unwrap()
    };
    let extended = cfg!(feature = "extended");
    let edition = if extended { "extended" } else { "original" };
    let version = invoke(&["--version"]);
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim(),
        format!("amateras {} ({edition})", env!("CARGO_PKG_VERSION"))
    );
    let help = invoke(&["--help"]);
    assert_eq!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("profile KEY"),
        extended
    );
    let profile = invoke(&["profile", "agent::dm"]);
    assert_eq!(profile.status.success(), extended);
    if extended {
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&profile.stdout).unwrap(),
            serde_json::json!({"gateway":"default","storage":null})
        );
    }
}
