use amateras_agent::{
    gateway::{session_identity::*, session_route_identity::*},
    hermes_cli::route_identity::normalize_route_base_url,
};
use serde_json::json;
use std::path::PathBuf;

#[test]
fn exact_subject_and_digest_match_unicode_receipt() {
    let i = json!({"provider":"slack","issuer":"T1","user_id":"猫😀"});
    let s = authenticated_subject(&i);
    assert_eq!(s, r#"auth:v1:["slack","T1","\u732b\ud83d\ude00"]"#);
    assert_eq!(
        parse_authenticated_subject(&s).unwrap(),
        ["slack", "T1", "猫😀"]
    );
    assert_eq!(
        authenticated_principal_digest(&i),
        "principal:dashboard:58536bf1e215866e8261354492fd74fb"
    );
    let other = json!({"provider":"slack","issuer":"T2","user_id":"猫😀"});
    assert_ne!(
        authenticated_principal_digest(&i),
        authenticated_principal_digest(&other)
    );
}
#[test]
fn invalid_or_reserved_subjects() {
    for raw in [
        r#"["p","i","u"]"#,
        "auth:v1:[]",
        r#"auth:v1:["p",1,"u"]"#,
        r#"auth:v1:["p","i","u",null]"#,
    ] {
        assert!(parse_authenticated_subject(raw).is_none());
    }
    for identity in [
        json!(null),
        json!({"user_id":" ","provider":"slack"}),
        json!({"provider":"server-internal","user_id":"server-internal"}),
    ] {
        assert!(!is_authenticated_identity(&identity))
    }
}
#[test]
fn local_name_alone_does_not_establish_native_provenance() {
    let mut i = json!({"user_id":"123","provider":"local","profile_id":"p","instance_id":"i"});
    assert!(authenticated_subject(&i).starts_with(AUTH_SUBJECT_PREFIX));
    i["capabilities"] = json!([]);
    assert_eq!(authenticated_subject(&i), "123");
}

fn lookup(p: &str) -> Option<PathBuf> {
    matches!(p, "main" | "support").then(|| PathBuf::from(p))
}
#[test]
fn transport_owns_authorization_even_when_runtime_changes() {
    let i = resolve_identity("main", Some("support"), Some("main"), true, lookup).unwrap();
    assert_eq!(i.authorization_home, PathBuf::from("support"));
    assert_eq!(i.runtime_home, PathBuf::from("main"));
    assert_eq!(
        restore_identity("main", Some("support"), None, true, lookup).unwrap(),
        Some(i)
    );
    let fresh = resolve_identity("main", Some("support"), None, true, lookup).unwrap();
    assert_eq!(fresh.runtime_profile, "support");
}
#[test]
fn unserved_routes_never_fall_back() {
    assert!(resolve_identity("main", None, Some("../other"), true, lookup).is_err());
    assert!(restore_identity("main", Some("missing"), None, true, lookup).is_err());
    assert!(restore_identity("main", None, None, true, lookup)
        .unwrap()
        .is_none());
    assert_eq!(
        resolve_identity("main", Some("support"), None, false, lookup)
            .unwrap()
            .runtime_profile,
        "main"
    );
}

#[test]
fn endpoint_identity_preserves_query_case_and_zone() {
    for (s, want) in [
        ("HTTPS://A:443/p/#F", "https://a/p"),
        ("http://Owner@A:80/p/?", "http://Owner@a/p/?"),
        (
            "https://[FE80::2%25Zone]:443/?T=ABC#x",
            "https://[fe80::2%25Zone]/?T=ABC",
        ),
        ("https://HOST:65536/p", "https://HOST:65536/p"),
        ("https://A/ /", "https://A/ /"),
        ("http://a:8080/v//", "http://a:8080/v/"),
    ] {
        assert_eq!(normalize_route_base_url(s), want)
    }
}
#[test]
fn keyed_endpoint_display_name_cannot_shadow_builtin() {
    let config =
        json!({"providers":{"work":{"name":"OpenRouter","base_url":"https://ORG:443/a/"}}});
    assert_eq!(
        configured_entry_key("custom:work", &config).as_deref(),
        Some("work")
    );
    assert!(configured_entry_key("custom:openrouter", &config).is_none());
    let a = json!({"provider":"work"});
    assert!(same_route(
        &a,
        &json!({"provider":"custom","base_url":"https://org/a"}),
        &config
    ));
    assert!(!same_route(&a, &json!({"provider":"openrouter"}), &config));
    assert!(!same_route(
        &a,
        &json!({"provider":"custom:work","base_url":"https://org/b"}),
        &config
    ));
}
#[test]
fn legacy_aliases_and_automatic_routes() {
    let config = json!({"model":{"base_url":"https://example.invalid"},"custom_providers":[{"name":"Own Server","base_url":"https://org"}]});
    assert_eq!(profile_route_identity(&config), "custom");
    assert_eq!(
        resolved_route(&json!({"provider":"custom:own-server"}), &config).1,
        "https://org"
    );
    assert!(same_route(
        &json!({"provider":"ollama"}),
        &json!({"provider":"vllm"}),
        &config
    ));
    assert!(same_route(
        &json!({}),
        &json!({"provider":"custom:own-server"}),
        &config
    ));
    assert!(!same_route(
        &json!({"provider":"anthropic"}),
        &json!({"provider":"openrouter"}),
        &config
    ));
}
