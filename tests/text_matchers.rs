use amateras_agent::{
    agent::{
        agent_runtime_helpers::trailing_continue_intent,
        auxiliary_client::affordable_max_tokens_from_error,
        transports::{
            base::ProviderTransport,
            chat_completions::{route_requires_mistral_tool_ids, ChatCompletionsTransport},
        },
    },
    gateway::run::needs_docker_media_warning,
    hermes_cli::{config::ENV_PLACEHOLDER_PATTERN, config_env_routing::Routing},
};
use serde_json::json;

#[test]
fn conversation_route_by_host_or_model() {
    assert!(route_requires_mistral_tool_ids(" MISTRAL ", "", ""));
    assert!(route_requires_mistral_tool_ids(
        "",
        "",
        "https://api.mistral.ai/v1"
    ));
    assert!(!route_requires_mistral_tool_ids(
        "",
        "",
        "https://mistral.ai.example.org/mistral.ai"
    ));
    assert!(route_requires_mistral_tool_ids(
        "proxy",
        "vendor/Devstral-small",
        ""
    ));
}

#[test]
fn conversation_paired_ids() {
    for id in ["call_long_id", "aZ1234567"] {
        let rows = [
            json!({"role":"assistant","tool_calls":[{"id":id,"function":{"name":"read","arguments":"{}"}}]}),
            json!({"role":"tool","tool_call_id":id,"content":"ok"}),
        ];
        let wire = ChatCompletionsTransport
            .convert_messages(&rows, &json!({"model":"codestral"}))
            .unwrap();
        let mapped = wire[0]["tool_calls"][0]["id"].as_str().unwrap();
        assert_eq!(mapped.len(), 9);
        assert_eq!(wire[1]["tool_call_id"], mapped);
        assert_eq!(mapped == id, id.len() == 9);
        assert_eq!(
            ChatCompletionsTransport
                .convert_messages(&rows, &json!({}))
                .unwrap()[1]["tool_call_id"],
            id
        );
    }
}

#[test]
fn conversation_tail() {
    assert!(trailing_continue_intent("Done. I’ll now check."));
    assert!(!trailing_continue_intent("I'll now check. Done."));
    assert!(!trailing_continue_intent("I'll now wait for approval."));
    assert!(!trailing_continue_intent(&format!(
        "{} I'll now check.",
        "木".repeat(400)
    )));
}

#[test]
fn conversation_affordable_limit() {
    assert_eq!(
        affordable_max_tokens_from_error("can only afford less. CAN ONLY AFFORD 1,024 tokens"),
        Some(960)
    );
    for bad in ["575", "1,23", "800.5", "999x"] {
        assert_eq!(
            affordable_max_tokens_from_error(&format!("can only afford {bad}")),
            None
        );
    }
}

#[test]
fn settings_mounts() {
    for path in ["/output", "/outputs"] {
        let mounts = json!([null, format!("C:/work:{path}:rw")]).to_string();
        assert!(!needs_docker_media_warning(" Docker ", &["slack"], &mounts));
    }
    for raw in ["bad", r#"["/outputs:/other"]"#, r#"["a:/output/sub"]"#] {
        assert!(needs_docker_media_warning(
            "docker",
            &["local", "slack"],
            raw
        ));
        assert!(!needs_docker_media_warning(
            "docker",
            &["api_server", "local", "webhook"],
            raw
        ));
        assert!(!needs_docker_media_warning("local", &["slack"], raw));
    }
}

#[test]
fn settings_registry() {
    let mut routing = Routing::default();
    routing.declare("LOCAL_SAMPLE");
    assert!(routing.is_env_setting_key("local_sample"));
    assert!(routing.is_env_owned_elsewhere("LOCAL_SAMPLE_12", None));
    assert!(!routing.is_env_owned_elsewhere("LOCAL_SAMPLE_12a", None));
    assert!(routing.is_env_setting_key("CUSTOM_2"));
    assert!(!routing.is_env_setting_key("CUSTOM_2\n"));
    assert!(!routing.is_env_setting_key("9VAR"));
    assert!(ENV_PLACEHOLDER_PATTERN.is_match("${LOCAL_SAMPLE}"));
    assert!(!ENV_PLACEHOLDER_PATTERN.is_match("${LOCAL_SAMPLE:-fallback}"));
}
