use amateras_agent::{
    agent::agent_runtime_helpers::extract_reasoning,
    hermes_cli::{
        config::{manifest_env_info, manifest_secret_envs, platform_manifest_env_entries},
        config_defaults_env::OptionalEnvVars,
        config_env_routing::Routing,
        plugins_manifest::{require_declared_env, validate_config_schema, PluginManifest},
    },
};
use serde_json::{json, Value};

#[test]
fn declaration_names_separate_optional() {
    let m = json!({"requires_env":["ONE_KEY",false,{"name":"bad key"},{"name":"TWO_KEY","password":false}],"optional_env":[{"name":"THREE","secret":true},{"name":"FOUR","password":false,"secret":true}]});
    let required = platform_manifest_env_entries(&m, false);
    assert_eq!(required.len(), 2);
    assert!(required[0].secret && !required[1].secret);
    let all = platform_manifest_env_entries(&m, true);
    assert_eq!(all.len(), 4);
    assert!(all[2..].iter().all(|v| !v.required && v.secret));
}

#[test]
fn declaration_core_and_categories() {
    let m = json!({"kind":"platform","requires_env":["core_key","bot_token",{"name":"OTHER_JSON","category":"storage"}]});
    let other = json!({"kind":"tool","requires_env":["IGNORE_TOKEN"]});
    let manifests = [("chat", &m), ("tools", &other)];
    assert_eq!(
        manifest_secret_envs(&manifests, ["CORE_KEY"])
            .into_iter()
            .collect::<Vec<_>>(),
        vec!["BOT_TOKEN"]
    );
    let form = manifest_env_info(&manifests);
    assert_eq!(form["BOT_TOKEN"]["description"], "chat configuration");
    assert!(!form.contains_key("IGNORE_TOKEN"));
}

#[test]
fn declaration_first_label_and_strongest_mask() {
    let a = json!({"label":"A","requires_env":[{"name":"bot_name","prompt":"Bot","default":"should not copy","value":"no"}]});
    let b = json!({"label":"B","optional_env":[{"name":"BOT_NAME","secret":true}]});
    let form = manifest_env_info(&[("a", &a), ("b", &b)]);
    assert_eq!(form.len(), 1);
    assert_eq!(
        form["BOT_NAME"],
        json!({"description":"A configuration","prompt":"Bot","password":true,"category":"messaging","url":null})
    );
}

#[test]
fn declaration_resolves_lazy_provider_before_insert() {
    let table = OptionalEnvVars::default();
    table.arm(
        |_| {
            Ok(
                [("provider_key".to_string(), json!({"category":"provider"}))]
                    .into_iter()
                    .collect(),
            )
        },
        None,
    );
    let m = json!({"requires_env":["PROVIDER_KEY","CHAT_NAME"]});
    assert_eq!(table.register_platforms(&[("chat", &m)]).unwrap(), 1);
    assert_eq!(table.register_platforms(&[("chat", &m)]).unwrap(), 0);
    assert_eq!(
        table.get("provider_key").unwrap().unwrap()["category"],
        "provider"
    );
    assert!(!table.contains_key("PROVIDER_KEY").unwrap());
}

#[test]
fn routing_registered_names_and_schema() {
    let data =
        json!({"requires_env":["BOT_NAME","invalid name"],"optional_env":[{"name":"CHAT_ROOM"}]});
    let mut routing = Routing::default();
    routing.note_loaded_plugin_env("demo", &data);
    assert_eq!(routing.loaded_plugin_env().len(), 2);
    let manifest = PluginManifest {
        name: "demo".into(),
        key: "demo".into(),
        kind: "platform".into(),
        version: "1".into(),
        requires_plugins: vec![],
        data,
    };
    assert!(require_declared_env(&manifest, "CHAT_ROOM").is_ok());
    assert!(require_declared_env(&manifest, "invalid name").is_err());
    assert!(require_declared_env(&manifest, "chat_room").is_err());
    let schema = json!({"field":{"type":"int","required":true}});
    for bad in [json!({}), json!({"field":"1"})] {
        assert_eq!(validate_config_schema("demo", &schema, &bad).len(), 1);
    }
    assert!(validate_config_schema("demo", &schema, &json!({"field":1})).is_empty());
}

#[test]
fn routing_structured_response_precedes_inline() {
    let m = json!({"reasoning":["one",{"text":"two"}],"reasoning_content":"onetwo","reasoning_details":[{"summary":"first","thinking":"ignore"},{"content":"next"},{"text":"first"}],"content":"<think>ignore</think>"});
    assert_eq!(
        extract_reasoning(&m).as_deref(),
        Some("onetwo\n\nfirst\n\nnext")
    );
}

#[test]
fn routing_blocks_and_inline_tags() {
    let m = json!({"content":[{"type":"thinking","thinking":"block","signature":"sig"},{"type":"text","text":"no"}]});
    assert_eq!(extract_reasoning(&m).as_deref(), Some("block"));
    let inline = json!({"content":"先<THINK> A </think><think>A</think>後<思考>日本語</思考><think>unfinished"});
    assert_eq!(extract_reasoning(&inline).as_deref(), Some("A\n\n日本語"));
    assert_eq!(extract_reasoning(&Value::Null), None);
}
