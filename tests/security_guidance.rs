use amateras_agent::security_guidance::{guarded_write, inspect, Mode, Report, MAX_BYTES};
use std::path::Path;
const INPUT: &[u8] = b"# example\r\nexport NODE_TLS_REJECT_UNAUTHORIZED = '0' # local\r\n";

#[test]
fn reject_before_commit_and_warn_with_identical_bytes() {
    let p = Path::new("app/.env.local");
    let rejected =
        guarded_write(p, INPUT, Mode::Block, |_, _| panic!("commit reached")).unwrap_err();
    let (warning, saved) = guarded_write(p, INPUT, Mode::default(), |path, b| {
        assert_eq!(path, p);
        b.to_vec()
    })
    .unwrap();
    assert_eq!(saved, INPUT);
    assert_eq!(warning, rejected);
    let Report::Checked(items) = warning else {
        panic!()
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].line, 2);
    assert!(!format!("{items:?}").contains("local"));
}

#[test]
fn path_scope_comments_and_multiple_matches() {
    let file = Path::new("repo/.github/workflows/build.yml");
    let data = b"permissions: write-all\n# permissions: write-all\n  permissions: \"write-all\"";
    let Report::Checked(items) = inspect(file, data) else {
        panic!()
    };
    assert_eq!(items.iter().map(|x| x.line).collect::<Vec<_>>(), [1, 3]);
    assert!(inspect(Path::new("notes.md"), data).permits(Mode::Block));
    assert!(inspect(file, b"permissions: read-all").permits(Mode::Block));
    assert!(inspect(Path::new(".env"), b"# NODE_TLS_REJECT_UNAUTHORIZED=0").permits(Mode::Block));
}

#[test]
fn unscanned_is_distinct_and_blocked() {
    let p = Path::new("file");
    let full = "界".repeat(MAX_BYTES / 3) + "x";
    assert_eq!(full.len(), MAX_BYTES);
    assert!(inspect(p, full.as_bytes()).permits(Mode::Block));
    for (bytes, expected) in [
        (vec![0], Report::Binary),
        (vec![255], Report::InvalidUtf8),
        (vec![255; MAX_BYTES + 1], Report::TooLarge),
    ] {
        assert_eq!(
            guarded_write(p, &bytes, Mode::Block, |_, _| panic!()).unwrap_err(),
            expected
        );
        assert!(expected.permits(Mode::Warn));
    }
}

#[test]
fn caller_can_reject_stale_revision() {
    let (_, outcome) = guarded_write(Path::new("file"), b"", Mode::Block, |_, _| {
        Err::<(), _>("stale")
    })
    .unwrap();
    assert_eq!(outcome, Err("stale"));
}

#[test]
fn extended_rules_only() {
    let p = Path::new("net.rs");
    let Report::Checked(items)=inspect(p,b"// .danger_accept_invalid_certs(true)\nclient.danger_accept_invalid_certs( true );\n-----BEGIN PRIVATE KEY-----") else{panic!()};
    assert_eq!(items.len(), if cfg!(feature = "extended") { 2 } else { 0 });
}

#[cfg(feature = "extended")]
#[test]
fn cli_is_read_only_and_redacted() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("guidance-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join(".env");
    let mut child = Command::new(env!("CARGO_BIN_EXE_amateras"))
        .env_clear()
        .arg("check-write")
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(INPUT).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(!path.exists());
    std::fs::remove_dir(dir).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["findings"][0]["line"], 2);
    for bytes in [out.stdout, out.stderr] {
        assert!(!String::from_utf8(bytes).unwrap().contains("NODE_TLS"))
    }
}
