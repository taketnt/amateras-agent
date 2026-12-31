use amateras_agent::agent::{
    api_error_summary::clean_error_message,
    redact::{diagnostic, Policy},
    redact_approval_display::sanitize_command_for_display as display,
    redact_command_segments::segments,
    redact_vault_values::Vault,
};
use serde_json::json;
#[test]
fn diagnostic_masks_assignments_and_connection_parameters_before_truncation() {
    for raw in [
        "Authorization: Bearer top-secret-value",
        "Proxy-Authorization: Basic top-secret-value",
        "postgres://user:top-secret-value@db.invalid/test",
        "redis://db.invalid/?password=top-secret-value&db=3",
        "PWD={top-secret-value;other};db=ok",
        "machine example login me password top-secret-value",
        "API_KEY = top-secret-value",
        "clientSecret: top-secret-value",
        "Cookie: session=top-secret-value",
        "AWS_SECRET_ACCESS_KEY=top-secret-value",
        "credential_process = top-secret-value",
        "X-Goog-Api-Key: top-secret-value",
    ] {
        assert!(!diagnostic(raw).contains("top-secret-value"), "{raw}");
        assert!(
            !clean_error_message(raw).contains("top-secret-value"),
            "{raw}"
        )
    }
    assert_eq!(diagnostic("API_KEY=$TEST_TOKEN"), "API_KEY=$TEST_TOKEN");
    assert_eq!(diagnostic("通常の文章です。"), "通常の文章です。");
}
#[test]
fn diagnostic_handles_control_codes_multiline_keys_and_token_shapes() {
    for raw in [
        "sk-abcd\u{200b}efghijklmnop",
        "sk-abcd\x1b[32mefghijklmnop",
        "0123456789abcdef0123456789abcdef.abcdefghijklmnop",
    ] {
        assert_eq!(diagnostic(raw), "***", "{raw}")
    }
    assert_eq!(
        diagnostic("0123456789abcdef0123456789abcdef.sqlite3"),
        "0123456789abcdef0123456789abcdef.sqlite3"
    );
    assert!(
        !diagnostic("prefix\n-----BEGIN RSA PRIVATE KEY-----\nABCDEFgh12345\n").contains("ABCDEF")
    );
    assert!(!diagnostic("X7iV98231nwpRZG1\n-----END PRIVATE KEY-----").contains("X7iV"));
    let id = amateras_agent::gateway::hosted_room_attachments::encode_content_base64(
        b"123456789012345678",
    );
    assert_eq!(
        diagnostic(&format!("{id}.abcdef.{}", "x".repeat(27))),
        "***"
    );
    assert_eq!(diagnostic(&format!("mfa.{}", "x".repeat(84))), "***")
}
#[test]
fn diagnostic_structured_collisions_and_independent_profiles() {
    let mut vault = Vault::default();
    assert!(vault.register("private-one"));
    assert!(vault.register("private-two"));
    let mut policy =
        Policy::new(&json!({}), &vault, &json!({"SERVICE_TOKEN":"hidden-1234"})).unwrap();
    vault.clear();
    let other = Policy::new(
        &json!({"security":{"redact_phone_numbers":false}}),
        &vault,
        &json!({}),
    )
    .unwrap();
    assert_eq!(other.text("private-one"), "private-one");
    assert_eq!(other.text("+12025550123"), "+12025550123");
    assert_eq!(policy.text("+12025550123"), "***");
    assert!(policy.add_pattern("[bad").is_err());
    policy.add_pattern("customer-[0-9]+").unwrap();
    let safe=policy.value(&json!({"private-one":"customer-123","private-two":"hidden-1234","***":42,"more":[{"accessToken":12345,"name":"private-one"}]}));
    assert_eq!(safe.as_object().unwrap().len(), 4);
    assert_eq!(safe["***"], 42);
    for token in [
        "customer-123",
        "hidden-1234",
        "private-one",
        "private-two",
        "12345",
    ] {
        assert!(!safe.to_string().contains(token), "{token} {safe}")
    }
    assert!(!policy.text("private-\u{200b}one").contains("one"));
    assert_eq!(policy.value(&json!("A".repeat(1024))), "[base64 omitted]")
}
#[test]
fn diagnostic_approval_preserves_japanese_and_surfaces_hidden_content() {
    assert_eq!(display("通常\n  字下げ", false), "通常\n  字下げ");
    assert_eq!(display("a\u{202e}b", false), "a\\u202eb");
    assert_eq!(display("a\u{200d}b", true), "a\u{200d}b");
    assert_eq!(
        display("a\u{200b}\u{200b}\u{200b}\u{200b}b", false),
        "a⟨\\u200b ×4⟩b"
    );
    assert!(
        display(&format!("echo{}tail", " ".repeat(30)), false).ends_with("whitespace chars⟩ tail")
    );
    assert_eq!(display("a\n\n\n\nb", false), "a\n⟨+3 blank lines⟩\nb");
    let cmd = "echo 'x;y' && echo a\\;b";
    assert_eq!(segments(cmd).concat(), cmd);
    assert_eq!(segments(cmd).len(), 4)
}
#[cfg(unix)]
#[test]
fn diagnostic_path_checks_reject_symlink_escape() {
    use amateras_agent::agent::{file_safety, read_deny_index::Index};
    use std::{fs, os::unix::fs::symlink, path::Path};
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tmp")
        .join(format!("redact-{}-1", std::process::id()));
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("visible"), "ok").unwrap();
    fs::write(root.join("other"), "sandbox").unwrap();
    symlink("../other", work.join("link")).unwrap();
    let index = Index::default();
    assert!(index.checked(&work, Path::new("visible")).is_ok());
    for path in ["link", "../other", ".envrc"] {
        assert!(index.checked(&work, Path::new(path)).is_err())
    }
    assert!(file_safety::is_credential_name("TEST.PEM"));
    assert!(file_safety::is_nt_namespace_path(r"\\?\C:\work"));
    fs::remove_file(work.join("link")).unwrap();
    fs::remove_file(work.join("visible")).unwrap();
    fs::remove_file(root.join("other")).unwrap();
    fs::remove_dir(work).unwrap();
    fs::remove_dir(root).unwrap()
}

use amateras_agent::{
    agent::secret_sources::{
        _cache::Cache,
        base::{ErrorKind, Values},
        bitwarden, command, onepassword, registry,
    },
    hermes_cli::{
        debug, debug_redaction,
        secret_snapshot::{Layer, Snapshot},
    },
};
#[test]
fn sources_order_preserves_bootstrap_and_profile() {
    let mut env = command::parse_dotenv_map(b"OP_SESSION_a=own\nLOCKED=launch\n").unwrap();
    let a =
        command::parse_dotenv_map(b"S_TOKEN_WORK_A=local\nOP_SESSION_a=bad\nLOCKED=bad").unwrap();
    let b = command::parse_dotenv_map(b"S_TOKEN=other").unwrap();
    let applied = registry::apply_all(
        &mut env,
        "work-a",
        &["LOCKED".into()].into(),
        &["OP_SESSION_a".into()].into(),
        &[("first", &a, true), ("second", &b, true)],
    );
    assert_eq!(env["S_TOKEN"], "local");
    assert_eq!(applied.owners["S_TOKEN"], "first");
    assert_eq!(env["OP_SESSION_a"], "own");
    assert_eq!(env["LOCKED"], "launch");
    assert!(command::parse_dotenv_map(b"A=ok\0").is_err());
}
#[test]
fn sources_cache_invalidates_on_auth_failure() {
    let mut c = Cache::default();
    let data = Values::from([("A".into(), "x".into())]);
    c.resolve("one", "vault", 0., 1., || Ok(data)).unwrap();
    assert!(!c.resolve("one", "vault", 0.5, 1., || panic!()).unwrap().1);
    let fail = || Err(ErrorKind::Timeout);
    assert!(c.resolve("two", "vault", 2., 1., fail).is_err());
    assert!(c.resolve("one", "vault", 2., 1., fail).unwrap().1);
    assert!(c
        .resolve("one", "vault", 3., 1., || Err(ErrorKind::AuthFailed))
        .is_err());
    assert!(c.resolve("one", "vault", 4., 1., fail).is_err());
}
#[test]
fn sources_scope_and_limits() {
    let refs = onepassword::references(&json!({"A":"op://a/b/c","B":"https://x"}));
    assert_eq!(refs.1, 1);
    assert_eq!(refs.0.len(), 1);
    assert_eq!(
        bitwarden::retry_delay("Try again in 30 seconds", 0),
        Some(5)
    );
    let rows = json!([{"projectId":"b","key":"A","value":"wrong"},{"projectId":"a","key":"A","value":"right"}]);
    assert_eq!(bitwarden::project_values(&rows, "a").unwrap()["A"], "right");
}
#[test]
fn sources_snapshot_isolates_profiles() {
    let layers = [
        (
            Layer::Launch,
            command::parse_dotenv_map(b"PRIVATE=yes").unwrap(),
        ),
        (
            Layer::ProfileDotenv,
            command::parse_dotenv_map(b"A=mine\namateras_home=bad").unwrap(),
        ),
        (
            Layer::ManagedDotenv,
            command::parse_dotenv_map(b"A=managed").unwrap(),
        ),
    ]
    .into();
    let s = Snapshot::resolve(&layers, false);
    assert_eq!(s.get("PRIVATE"), None);
    assert_eq!(s.get("amateras_home"), None);
    assert_eq!(s.get("A"), Some((Layer::ManagedDotenv, "managed")));
}
#[test]
fn sources_summary_omits_messages_and_user_keys() {
    let log="2026-01-01 01:02:03 ERROR private: HTTP 429 private\n2026-01-01 01:02:04 INFO api: HTTP 200";
    let v = debug::summary(
        log,
        &json!({"model":{"private":"private"},"private":true}),
        &json!({"model":{}}),
    );
    assert!(!v.to_string().contains("private"));
    assert_eq!(v["logs"]["http_status"], json!({"429":1}));
    let p = Policy::new(&json!({}), &Vault::default(), &json!({})).unwrap();
    assert!(
        !debug_redaction::preview(&p, "private@a.test https://example.test/?foo=private")
            .contains("private")
    );
}
