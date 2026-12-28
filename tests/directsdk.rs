#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn explicit_local_provider_only() {
    let dir = std::env::temp_dir().join(format!("amateras-directsdk-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |auth: &str| {
        Command::new(env!("CARGO_BIN_EXE_amateras"))
            .env_clear()
            .env("PATH", &dir)
            .env("HOME", &dir)
            .env("AUTH", auth)
            .args(["chat", "--provider", amateras_agent::directsdk::ID, "hello"])
            .output()
            .unwrap()
    };
    assert!(!run("claude.ai").status.success());
    let exe = dir.join("claude");
    fs::write(
        &exe,
        r#"#!/bin/sh
if [ "$1" = auth ]; then
 printf '{"loggedIn":true,"authMethod":"%s"}\n' "$AUTH"
 exit 0
fi
echo called >> "$HOME/calls"
[ "$1" = -p ] && [ "$DISABLE_AUTOUPDATER" = 1 ] || exit 2
case "$*" in *"--tools  --strict-mcp-config"*"--no-session-persistence"*) ;; *) exit 3;; esac
read -r frame
case "$frame" in *hello*) ;; *) exit 4;; esac
echo '{"type":"system"}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"received"}'
"#,
    )
    .unwrap();
    fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!run("api_key").status.success());
    assert!(!dir.join("calls").exists());
    let out = run("claude.ai");
    assert!(out.status.success(), "{:?}", out.stderr);
    assert_eq!(out.stdout, b"{\"answer\":\"received\"}\n");
    assert_eq!(fs::read_to_string(dir.join("calls")).unwrap(), "called\n");
    fs::remove_dir_all(dir).unwrap();
}
