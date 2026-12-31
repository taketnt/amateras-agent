use amateras_agent::{
    agent::{
        api_error_summary::is_provider_stream_parse_error,
        api_request_hooks::invoke_named_error_hook,
        checkpoints::file_versions::{failures::FileVersionError, parse_versions},
        error_classifier::{classify_api_error, FailoverReason},
        errors::MoAPresetNotFoundError,
        runtime_session_store::failures::WorkerOwnerChanged,
        turn_api_error::is_local_validation_error,
    },
    native::failure::{first_named_cause, identify, is_a, lookup, NamedFailure},
    tools::mcp::errors::{
        checked_remote_url, classify_mcp_failure, format_connect_error, node_abi_diagnostic,
        Failure,
    },
};
use serde_json::json;
#[test]
fn agent_parents() {
    let e = WorkerOwnerChanged::new("changed");
    let k = identify(&e).unwrap();
    for n in [
        "WorkerOwnerChanged",
        "WorkerPersistenceError",
        "RuntimeError",
        "Exception",
    ] {
        assert!(k.is_a(n))
    }
    assert!(!k.is_a("ValueError"));
    assert_eq!(lookup("WorkerOwnerChanged"), Some(k));
    assert!(lookup("unregistered").is_none());
    assert_eq!(
        identify(&MoAPresetNotFoundError("x".into())).unwrap().name,
        "MoAPresetNotFoundError"
    );
}
#[test]
fn agent_classification() {
    assert!(is_local_validation_error(
        &json!({"type":"FileVersionError"})
    ));
    assert!(is_local_validation_error(&json!({"type":"Unfreezable"})));
    for (name, msg) in [
        ("Unfreezable", "NoneType is not iterable"),
        ("TypeError", "nonetype NOT ITERABLE"),
        ("ValueError", "EOF while parsing an object at line 1"),
        ("JSONDecodeError", "bad"),
        ("SSLError", "bad"),
        ("UnicodeEncodeError", "bad"),
    ] {
        assert!(!is_local_validation_error(
            &json!({"type":name,"message":msg})
        ))
    }
    assert!(is_provider_stream_parse_error(
        "FileVersionError",
        "expected value at line 1"
    ));
    assert_eq!(
        classify_api_error(
            &json!({"type":"LiveEndpointUnavailable","message":"offline"}),
            "",
            "",
            0.
        )
        .reason,
        FailoverReason::Timeout
    );
}
#[test]
fn agent_checkpoint_source() {
    let e = parse_versions(b"\0abc bad reason").err().unwrap();
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(first_named_cause(&e).unwrap().name, "FileVersionError");
    assert!(e.get_ref().unwrap().is::<FileVersionError>());
}
#[test]
fn agent_hook() {
    let e = FileVersionError::new("private").caused_by(std::io::Error::other("inner"));
    assert_eq!(e.to_string(), "private");
    assert!(!format!("{e:?}").contains("private"));
    assert_eq!(
        e.snapshot(|_| "masked".into()),
        json!({"type":"FileVersionError","message":"masked"})
    );
    let mut seen = false;
    invoke_named_error_hook(
        &json!({}),
        &json!({"messages":[]}),
        &e,
        |_| "masked".into(),
        |name, p| {
            assert_eq!(name, "api_request_error");
            assert_eq!(p["error"]["type"], "FileVersionError");
            assert!(!p.to_string().contains("private"));
            seen = true;
        },
    );
    assert!(seen);
}
#[test]
fn tool_url() {
    let err = checked_remote_url("https://user:private@host/path").unwrap_err();
    assert!(is_a(identify(&err).unwrap().name, "ValueError"));
    assert!(!err.to_string().contains("private"));
    assert_eq!(
        checked_remote_url(" https://example.org/mcp ").unwrap(),
        "https://example.org/mcp"
    );
}
#[test]
fn tool_abi() {
    let e = node_abi_diagnostic(
        "private using NODE_MODULE_VERSION 115.\nThis version requires NODE_MODULE_VERSION 127",
    )
    .unwrap();
    assert!(e.to_string().contains("115") && e.to_string().contains("127"));
    assert!(!e.to_string().contains("private"));
    assert!(node_abi_diagnostic("other").is_none());
}
#[test]
fn tool_no_retry() {
    for kind in [
        "InvalidMcpUrlError",
        "NonMcpEndpointError",
        "McpCredentialsRejectedError",
        "NodeAbiMismatchError",
    ] {
        let e = Failure {
            kind,
            ..Default::default()
        };
        assert_eq!(classify_mcp_failure(&e), "permanent")
    }
    let e = Failure {
        kind: "McpCredentialsRejectedError",
        message: "private",
        ..Default::default()
    };
    assert_eq!(format_connect_error(&[e]), "MCP credentials rejected");
}
