use amateras_agent::{
    gateway::platforms::send_targets::parse_nonempty,
    plugins::platforms::slack::{
        adapter_config_readers::{extra_or_env_channel_set, extra_or_env_flag},
        adapter_image_batch::{collect_image_uploads, Upload},
        file_urls::{is_slack_file_url, is_slack_signin_redirect},
        send_targets::{parse_send_target, standalone_send},
    },
};
use serde_json::json;

#[test]
fn conversations_threads_and_standalone_media() {
    assert_eq!(parse_nonempty("   "), None);
    assert_eq!(parse_nonempty(" room "), Some(("room", None)));
    for channel in ["C12345678", "G12345678", "D12345678"] {
        assert_eq!(parse_send_target(channel), Some((channel.to_owned(), None)));
        let thread = format!(" {channel}:123.456 ");
        assert_eq!(
            parse_send_target(&thread),
            Some((channel.to_owned(), Some("123.456")))
        );
    }
    let policy = standalone_send();
    assert!(policy.media && policy.captionable && policy.empty_list_between_chunks);
    assert!(!policy.all_sends && !policy.sends_while_disabled);
}

#[test]
fn explicit_slack_user_references() {
    for raw in ["U12345678", "<@U12345678>", " <@U12345678|abc:xyz> "] {
        assert_eq!(
            parse_send_target(raw),
            Some(("user:U12345678".into(), None))
        );
    }
    assert_eq!(
        parse_send_target(" @A_b.1-z "),
        Some(("user_name:A_b.1-z".into(), None))
    );
    assert!(parse_send_target(&format!("@{}", "a".repeat(80))).is_some());
    assert!(parse_send_target(&format!("@{}", "a".repeat(81))).is_none());
    for raw in [
        "C1234567",
        "c12345678",
        "D12345678:x y",
        "C12345678:",
        "G12345678:a:b",
        "@",
        "@a b",
        "<@U12345678|>",
        "<@U12345678|abc>>",
        "U12345678:xyz",
    ] {
        assert!(parse_send_target(raw).is_none(), "{raw}");
    }
}

#[test]
fn slack_file_routes_and_signin_are_disjoint() {
    for raw in [
        "https://FILES.slack.com/files-pri/F/file%20name?x=1",
        "https://a.slack-files.com:443/files-tmb/T/F",
        "https://slack.com./files-pri/id",
        "https://slack-files.com/files-pri/id",
    ] {
        assert!(is_slack_file_url(raw), "{raw}");
        assert!(!is_slack_signin_redirect(raw));
    }
    let signin = "https://team.slack.com/?redir=files-pri";
    assert!(is_slack_signin_redirect(signin));
    assert!(!is_slack_file_url(signin));
    assert!(!is_slack_signin_redirect("https://team.slack.com//"));
}

#[test]
fn rejects_ambiguous_authorities_and_paths() {
    for host in [
        "example.org",
        "slack.com.example.org",
        "notslack.com",
        "x@slack.com",
        "slack.com@host",
        "a.slack.com:8443",
        "x\\@slack.com",
    ] {
        assert!(!is_slack_file_url(&format!("https://{host}/files-pri/F")));
        assert!(!is_slack_signin_redirect(&format!("https://{host}/")));
    }
    assert!(!is_slack_file_url("http://files.slack.com/files-pri/F"));
    for path in [
        "api/method",
        "files-pri",
        "files-pri/;only",
        "files-pri;x/id",
        "files-pri/..;x/api",
        "files-pri/%2e%2e%5capi",
        "files-tmb/./file",
        "files-pri/a%2f..%2fother",
        "files-pri/%252e",
        "files-pri/%0a",
        "files-pri/%ZZ",
    ] {
        assert!(
            !is_slack_file_url(&format!("https://files.slack.com/{path}")),
            "{path}"
        );
    }
}

#[test]
fn local_config_precedence_and_channel_lists() {
    let cfg = json!({"disabled":false,"empty":"","on":" On ","ids":[" C ","D","C",7],"number":42});
    assert!(!extra_or_env_flag(&cfg, "disabled", Some("yes"), false));
    assert!(!extra_or_env_flag(&cfg, "empty", Some("1"), true));
    assert!(!extra_or_env_flag(&cfg, "on", None, false));
    assert!(extra_or_env_flag(&cfg, "on", None, true));
    assert!(extra_or_env_flag(&cfg, "missing", Some("yes"), false));
    assert_eq!(
        extra_or_env_channel_set(&cfg, "ids", None, false),
        ["C", "D", "7"].map(str::to_owned).into()
    );
    assert!(extra_or_env_channel_set(&cfg, "empty", Some("C,D"), false).is_empty());
    assert!(extra_or_env_channel_set(&cfg, "number", None, false).is_empty());
    assert!(extra_or_env_channel_set(&cfg, "number", None, true).contains("42"));
    assert_eq!(
        extra_or_env_channel_set(&cfg, "missing", Some(" C, D, C,,"), false).len(),
        2
    );
}

#[test]
fn batch_keeps_order_alt_text_and_refused_urls() {
    let chunk = [
        ("file://missing", "skip"),
        ("file://allowed", "local"),
        ("refused", "fallback"),
        ("image", "photo"),
        ("plain", ""),
    ]
    .map(|(u, a)| (u.into(), a.into()));
    let b = collect_image_uploads(
        &chunk,
        |path| (path == "allowed").then(|| "photos/a.jpg".into()),
        |url| match url {
            "image" => Some(("image/jpeg".into(), vec![1])),
            "plain" => Some(("application/octet-stream".into(), vec![2])),
            _ => None,
        },
    );
    assert_eq!(b.alt_texts, ["skip", "local", "photo"]);
    assert_eq!(b.refused, [chunk[2].clone()]);
    assert!(matches!(&b.uploads[0],Upload::Local{filename,..} if filename=="a.jpg"));
    assert!(matches!(&b.uploads[1],Upload::Remote{filename,..} if filename=="image_1.jpg"));
    assert!(matches!(&b.uploads[2],Upload::Remote{filename,..} if filename=="image_2.png"));
}
