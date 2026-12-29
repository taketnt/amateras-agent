use amateras_agent::session_rules::{display_kinds::*, local_create::*, state_compat::*};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[test]
fn writer_metadata_and_downgrade() {
    let writer = release_for(4, BTreeSet::from(["z".into(), "a".into()]));
    let raw = writer.to_record().to_string();
    assert_eq!(
        parse_writer_record(Some(raw.as_bytes()), None).as_ref(),
        Some(&writer)
    );
    let target = release_for(3, BTreeSet::new());
    assert_eq!(target.version, "state-3+e3b0c442");
    let features = declared_features([
        "unrelated",
        "state_compat.feature.v1.z",
        "state_compat.feature.v1.",
        "state_compat.feature.v1.a",
    ]);
    let v = assess_state_compatibility(&features, Some(&writer), &target);
    assert_eq!(v.status, CompatStatus::IncompatibleDowngrade);
    assert_eq!(v.blocking_features, ["a", "z"]);
    assert!(require_compatible(v).is_err());
    assert!(require_compatible(assess_state_compatibility(
        &BTreeSet::new(),
        Some(&writer),
        &target
    ))
    .is_ok());
    let old = parse_writer_record(None, Some(2)).unwrap();
    assert_eq!(
        assess_state_compatibility(&features, Some(&old), &target).status,
        CompatStatus::IncompatibleUpgrade
    );
    assert_eq!(
        assess_state_compatibility(&features, Some(&target), &target).status,
        CompatStatus::Unverified
    );
    assert!(parse_writer_record(
        Some(br#"{"version":"v","schema_version":true,"features":[]}"#),
        None
    )
    .is_none());
    assert!(require_compatible(assess_state_compatibility(&features, None, &target)).is_err());
}

#[test]
fn retry_keeps_explicit_inputs_and_filters_saved_environment() {
    let rules = json!({"secret":null,"behaviour":["TZ"],"prefixes":["APP_","AMATERAS_","HERMES_"],"names":[]});
    let request = json!({"TZ":"UTC","APP_NAME":"a","APP_TOKEN":"hidden","AMATERAS_HOME":"hidden","HERMES_HOME":"hidden"});
    let filtered = normalise_client_env(&request, Some(&rules)).unwrap();
    assert_eq!(filtered, json!({"APP_NAME":"a","TZ":"UTC"}));
    assert!(is_secret_env_name("app_cookie"));
    assert!(!is_secret_env_name("BYPASS_CACHE"));
    assert!(normalise_client_env(&json!({"Z":false}), None).is_err());
    assert!(normalise_client_env(&json!({"Z":"a".repeat(256*1024)}), None).is_err());
    let saved = json!({"model_requested":"x","model":"x1","route_derived":["base_url"],"base_url":"a","prompt":"hello"});
    let policy = json!({"request_json":saved.to_string(),"client_env_json":filtered.to_string(),"client_env_rules_json":rules.to_string()});
    let mut retry = saved.clone();
    retry["model"] = "x2".into();
    retry["base_url"] = "b".into();
    assert!(same_create_retry(
        &policy,
        &retry.to_string(),
        &json!({"client_env":request})
    ));
    retry["prompt"] = "private-value".into();
    let detail = refused_retry_detail(&policy, &retry.to_string(), &json!({}));
    assert!(detail.ends_with("prompt, client_env"));
    assert!(!detail.contains("private-value"));
    assert!(!same_create_request("{}", r#"{"a":null}"#));
    assert!(!same_create_request(
        r#"{"route_derived":["prompt"]}"#,
        "{}"
    ));
    assert!(!same_create_request("broken", "{}"));
}
#[test]
fn presentation_does_not_change_producer_identity() {
    assert_eq!(identity_producer(r#"["cron",1]"#).as_deref(), Some("cron"));
    assert_eq!(identity_producer(r#"[3]"#), None);
    let n = notice_presentation(Some(&json!({"other":1})));
    assert_eq!(declare_user_presentation(None, &n), n);
    assert_eq!(
        declare_user_presentation(None, &Value::Null),
        json!({"presentation":"user"})
    );
    assert_eq!(
        declare_user_presentation(Some("process_complete"), &Value::Null),
        Value::Null
    );
}
