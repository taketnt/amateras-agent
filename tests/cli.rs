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

#[test]
fn continue_uses_saved_history_and_never_creates_a_missing_name() {
    let home = std::env::temp_dir().join(format!("amateras-cli-continue-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let invoke = |args: &[&str], input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_amateras"))
            .env_clear()
            .env("AMATERAS_HOME", &home)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    };
    let answer = b"{\"role\":\"assistant\",\"content\":\"done\"}\n";
    let created = invoke(&["chat", "--session", "review", "first"], answer);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    for args in [
        &["--resume", "review"][..],
        &["-c"][..],
        &["-r", "latest"][..],
    ] {
        let selected = invoke(args, b"");
        assert!(
            selected.status.success(),
            "{}",
            String::from_utf8_lossy(&selected.stderr)
        );
        let state: serde_json::Value = serde_json::from_slice(&selected.stdout).unwrap();
        assert_eq!(state["session_id"], "review");
        assert_eq!(state["status"]["rows"], 2);
    }
    let continued = invoke(&["chat", "-c", "-q", "second"], answer);
    assert!(
        continued.status.success(),
        "{}",
        String::from_utf8_lossy(&continued.stderr)
    );
    let lines = std::str::from_utf8(&continued.stdout)
        .unwrap()
        .lines()
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 2);
    let sent: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(sent["messages"][0]["content"], "first");
    assert_eq!(sent["messages"][2]["content"], "second");
    let missing = invoke(&["--continue", "unknown", "-q", "never sent"], b"");
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
    assert!(!invoke(&["status", "unknown"], b"").status.success());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn tui_requires_a_terminal_but_cli_override_preserves_commands() {
    let command = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_amateras"))
            .env_clear()
            .env("HERMES_TUI", "1")
            .args(args)
            .output()
            .unwrap()
    };
    let output = command(&["--tui"]);
    assert!(!output.status.success());
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("対話端末"));
    assert!(output.stdout.is_empty());
    let implicit = command(&[]);
    assert!(implicit.status.success());
    assert!(implicit.stdout.starts_with(b"amateras "));
    let version = command(&["--cli", "--tui", "--version"]);
    assert!(version.status.success());
    assert!(version.stdout.starts_with(b"amateras "));
}

#[test]
fn replay_respects_configured_pause() {
    let dir = std::env::temp_dir().join(format!(
        "replay-pause-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("ESTOP"), "paused").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_amateras"))
        .env_clear()
        .env("AMATERAS_HOME", &dir)
        .args(["chat", "Review"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("ESTOP"),
        "{output:?}"
    );
    assert!(output.stdout.is_empty());
    std::fs::remove_file(dir.join("ESTOP")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
