use amateras_agent::{
    agent::{anthropic_endpoints::*, auxiliary_client::fast_catalog_model, bedrock_adapter::*},
    gateway::{
        session::source_description,
        session_automation::identity_origin,
        slash_access::{ChatKind, SlashAccessPolicy},
        slash_commands_goals::authorize_goal,
    },
    hermes_cli::config::*,
};
use serde_json::json;

#[test]
fn model_rejection_is_scoped() {
    let point = json!({"cachePoint":{"type":"default"}});
    let request = json!({"modelId":"Nova","toolConfig":{"tools":[point]},"system":[point],"messages":[{"content":[point,{"text":"ok"}]},{"content":[point,{"cachePoint":{},"extra":1}]}]});
    let message = "extraneous cachePoint at #/messages/1/content";
    let mut state = CachePointRejections::default();
    let retry = state.recover(message, &request).unwrap();
    assert_eq!(retry["messages"][0]["content"], json!([{"text":"ok"}]));
    assert_eq!(
        retry["messages"][1]["content"],
        json!([{"cachePoint":{},"extra":1}])
    );
    assert_eq!(retry["system"], request["system"]);
    assert_eq!(retry["toolConfig"], request["toolConfig"]);
    assert!(state.recover(message, &retry).is_none());
    assert!(state.allowed("other", "messages"));
    assert!(!state.allowed("NOVA", "messages"));
    let mut prepared = request.clone();
    state.prepare(&mut prepared);
    assert_eq!(prepared, retry);
    state.reset();
    assert!(state.allowed("nova", "messages"));
}
#[test]
fn model_paths_and_noops() {
    for (msg, p) in [
        ("cachePoint not permitted #/toolConfig/tools/1", "tools"),
        ("extraneous cachepoint #/system/0", "system"),
        ("extraneous cachepoint", "tools"),
    ] {
        assert_eq!(cache_point_rejection_placement(msg), Some(p));
    }
    assert!(cache_point_rejection_placement("timeout cachePoint").is_none());
    let mut r = json!({"system":[{"cachePoint":{}}],"toolConfig":{"tools":[{"cachePoint":{}},{"toolSpec":{}}]}});
    assert!(strip_cache_points(&mut r, "tools"));
    assert!(strip_cache_points(&mut r, "system"));
    assert!(!strip_cache_points(&mut r, "system"));
    assert_eq!(r["toolConfig"]["tools"], json!([{"toolSpec":{}}]));
}
#[test]
fn model_family_and_replay() {
    assert!(is_kimi_family_endpoint("https://relay.invalid", "org/K3"));
    assert!(!is_kimi_family_endpoint(
        "https://api.kimi.com.invalid",
        "k30"
    ));
    assert!(is_deepseek_anthropic_endpoint(
        "https://api.deepseek.com/anthropic"
    ));
    assert!(!is_deepseek_anthropic_endpoint(
        "https://api.deepseek.com/v1?url=/anthropic"
    ));
    assert!(model_name_is_deepseek_thinking("org/DeepSeek-V4"));
    assert!(!model_name_is_deepseek_thinking("deepseek-chat"));
    for (m, p) in [
        ("anthropic.claude", "signed"),
        ("openai.gpt-6-sol", "issuer"),
        ("DeepSeek.R1", "strip"),
        ("other", "unsigned"),
    ] {
        assert_eq!(converse_replay_policy(Some(m)), p)
    }
    assert!(!model_supports_tool_use("amazon.titan-embed"));
    assert!(model_supports_prompt_cache("us.Amazon.Nova"));
}
#[test]
fn model_preference_and_exclusions() {
    assert_eq!(
        fast_catalog_model(&[
            "gpt-mini-latest:free",
            "gpt-5-mini",
            "V/GPT-MINI-LATEST",
            "gpt-mini-latest"
        ]),
        Some("V/GPT-MINI-LATEST")
    );
    assert_eq!(fast_catalog_model(&["gpt-mini-latest-thinking"]), None);
}
#[test]
fn local_permissions_are_separate() {
    let p=SlashAccessPolicy::from_extra(&json!({"allow_admin_from":["admin"],"user_allowed_commands":["/subgoal","reload_mcp","codex-runtime"]}),ChatKind::Direct).unwrap();
    assert!(authorize_goal(&p, "u", "add A", false).is_ok());
    assert!(authorize_goal(&p, "u", "clear", false).is_err());
    assert!(p.can_run_form("u", "model", "--runtime foo"));
    assert!(!p.can_run_form("u", "model", "other"));
    assert!(p.can_run_form("u", "reload", "MCP"));
    assert!(!p.can_run_form("u", "reload", "skills"));
}
#[test]
fn local_config_values() {
    for v in [json!("∞"), json!(-1), json!(" 0 "), json!("unlimited")] {
        assert_eq!(resolve_turn_limit(&v, 9), TURN_LIMIT_UNLIMITED)
    }
    for v in [json!(null), json!(true), json!("NaN"), json!([])] {
        assert_eq!(resolve_turn_limit(&v, 9), 9)
    }
    assert_eq!(resolve_turn_limit(&json!("12.7"), 9), 12);
    assert!(is_secret_config_key("mcp_servers.x.headers.X-API-Key"));
    assert!(!is_secret_config_key("TERMINAL_SSH_HOST"));
    assert!(is_secret_config_key("TERMINAL_SSH_PASSWORD"));
}
#[test]
fn local_origin() {
    let mut d = json!({"identity":"[\"heartbeat\",1,2]"});
    assert_eq!(identity_origin(&d), None);
    d["tick"] = json!(false);
    assert_eq!(identity_origin(&d), Some("process_notification"));
    assert_eq!(
        identity_origin(&json!({"identity":"[\"completion\"]"})),
        None
    );
    assert_eq!(
        source_description(&json!({"chat_type":"group","chat_name":"team","thread_id":"42"})),
        "group: team, thread: 42"
    );
}
#[test]
fn local_attachment() {
    let render = |mime: &str| {
        amateras_agent::acp_adapter::content::content_blocks_to_openai_user_content(
            &[json!({"type":"resource","resource":{"text":"a\u{0}b","mimeType":mime}})],
            &(),
        )
    };
    assert!(render("application/octet-stream")
        .as_str()
        .unwrap()
        .contains("Binary file omitted"));
    assert!(!render("application/json; charset=utf-8")
        .as_str()
        .unwrap()
        .contains("Binary file omitted"));
}
