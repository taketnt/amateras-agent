use amateras_agent::hermes_cli::{
    config_env_refs::Environment,
    config_env_routing::valid_name,
    env_loader::{inspect_inputs, Layers, CONSUMERS},
};
use std::collections::BTreeSet;
#[test]
fn catalog_unique_and_typed() {
    let mut modules = BTreeSet::new();
    for c in CONSUMERS {
        assert!(modules.insert(c.module) && !c.inputs.is_empty());
        let mut names = BTreeSet::new();
        for input in c.inputs {
            assert!(
                valid_name(input.name) && !input.name.contains("HERMES_"),
                "{input:?}"
            );
            assert!(names.insert(input.name));
            if let Some(v) = input.numeric_default {
                assert!(input.valid(v) && v.parse::<f64>().is_ok_and(f64::is_finite))
            }
        }
    }
    assert!(modules.contains("gateway/run"));
}
#[test]
fn catalog_restricted_snapshot() {
    let c = CONSUMERS
        .iter()
        .find(|c| c.module == "agent/chat_completion_helpers")
        .unwrap();
    let mut process = Environment::from([
        ("AMATERAS_STREAM_RETRIES".into(), "4".into()),
        ("PRIVATE_KEY".into(), "do-not-send".into()),
    ]);
    let layers = Layers::default();
    let v = c.settings(&process, &layers).unwrap();
    assert_eq!(v["AMATERAS_STREAM_RETRIES"], "4");
    assert_eq!(v["AMATERAS_STREAM_READ_TIMEOUT"], "120.0");
    assert!(!v.contains_key("PRIVATE_KEY"));
    process.insert("AMATERAS_STREAM_READ_TIMEOUT".into(), "NaN".into());
    assert_eq!(
        c.settings(&process, &layers).unwrap_err(),
        "AMATERAS_STREAM_READ_TIMEOUT"
    );
}
#[test]
fn report_precedence() {
    let key = "AMATERAS_STREAM_RETRIES".to_string();
    let process = Environment::from([(key.clone(), "99".into())]);
    let layers = Layers {
        own: Environment::from([(key.clone(), "8".into())]),
        managed: Environment::from([(key.clone(), "bad-value".into())]),
    };
    let result = inspect_inputs(&process, &layers, Some("agent/chat_completion_helpers")).unwrap();
    let row = result
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == key)
        .unwrap();
    assert_eq!(row["state"], "invalid");
    assert_eq!(row["shadowed"], true);
    assert_eq!(row["source"], "managed");
    assert!(!result.to_string().contains("bad-value"));
    assert!(inspect_inputs(&process, &layers, Some("agen")).is_err());
}
#[test]
fn report_no_values() {
    let process = Environment::from([
        (
            "AWS_BEARER_TOKEN_BEDROCK".into(),
            "credential-marker".into(),
        ),
        ("PRIVATE_KEY".into(), "secret-marker".into()),
    ]);
    let v = inspect_inputs(&process, &Layers::default(), Some("agent")).unwrap();
    let text = v.to_string();
    assert!(text.contains("AWS_BEARER_TOKEN_BEDROCK"));
    assert!(!text.contains("marker") && !text.contains("PRIVATE_KEY"));
}
#[test]
fn report_command() {
    use amateras_agent::hermes_cli::config::config_command;
    let home = std::env::temp_dir().join(format!("absent-{}-settings", std::process::id()));
    let text = config_command(
        &home,
        &[
            "config",
            "check",
            "--environment",
            "--module",
            "agent/checkpoints",
        ],
    )
    .unwrap();
    let rows: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(rows[0]["module"], "agent/checkpoints/manager");
    assert!(!home.exists());
}

#[test]
fn numeric_and_switch_formats() {
    let mut process = Environment::new();
    for (name, value) in [
        ("AMATERAS_AGENT_TIMEOUT", "inf"),
        ("AMATERAS_PLUGIN_PAYLOAD_MAX_CHARS", "not-an-integer"),
        ("AMATERAS_GATEWAY_BUSY_ACK_ENABLED", "unknown"),
        ("API_SERVER_PORT", "3.5"),
        ("AMATERAS_STREAM_READ_TIMEOUT", "-Infinity"),
        ("AMATERAS_PARENT_PID", "oops"),
    ] {
        process.insert(name.into(), value.into());
    }
    let report = inspect_inputs(&process, &Layers::default(), None).unwrap();
    for name in process.keys() {
        let rows = report
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["name"] == *name)
            .collect::<Vec<_>>();
        assert!(
            !rows.is_empty() && rows.iter().all(|row| row["state"] == "invalid"),
            "{name}"
        );
    }
}
