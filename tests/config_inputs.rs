use amateras_agent::{
    agent::{
        agent_init::{
            config_inputs::{AgentCfg, MemConfig},
            init_agent, parse_compression_config,
        },
        auxiliary_client::compression_threshold_for_model,
    },
    gateway::{run::retention_plan, run_turn_hygiene::hygiene_settings},
    hermes_cli::config::cfg_get,
    tools::process_registry_wait_policy::{config_inputs::EffectiveConfig, Delivery},
};
use serde_json::{json, Value};
#[test]
fn agent_dictionary_lookup() {
    let cfg = json!({"a.b":4,"a":{"b":null},"arr":[1]});
    assert_eq!(cfg_get(&cfg, &["a", "b"]), Some(&Value::Null));
    assert_eq!(cfg_get(&cfg, &["a.b"]), Some(&json!(4)));
    assert_eq!(cfg_get(&cfg, &["arr", "0"]), None);
    assert_eq!(cfg_get(&cfg, &["a", "b", "c"]), None);
    assert_eq!(cfg_get(&cfg, &[]), Some(&cfg));
    assert_eq!(cfg_get(&Value::Null, &[]), None);
}
#[test]
fn agent_scope_and_default() {
    let cfg = json!({"memory":{"nudge_interval":null},"skills":{"creation_nudge_interval":0},"agent":false});
    let m = MemConfig(&cfg["memory"]);
    assert_eq!(m.memory_char_limit(), 2200);
    assert!(m.nudge_interval().is_null());
    assert_eq!(AgentCfg(&cfg).skills_creation_nudge_interval(), 0);
    assert_eq!(AgentCfg(&cfg).agent_fast_auto_seconds(), 60);
    assert!(std::ptr::eq(
        m.nudge_interval(),
        &cfg["memory"]["nudge_interval"]
    ));
}
fn start(params: Value) -> Value {
    init_agent(
        &params,
        1.,
        || "demo".into(),
        || None,
        |_| true,
        |_, _| panic!(),
    )
    .unwrap()
}
#[test]
fn agent_init_config() {
    let state = start(
        json!({"config":{"agent":{"api_max_retries":0,"auto_recovery_cycles":-3,"text_verbosity":" HIGH ","run_budget_seconds":"12","empty_response_guard":{"enabled":"off"},"stall_guards":false},"model":{"streaming":"no","lmstudio_load_mode":"JIT"},"skills":{"creation_nudge_interval":"8"}}}),
    );
    assert_eq!(state["_api_max_retries"], 1);
    assert_eq!(state["_auto_recovery_cycles"], 0);
    assert_eq!(state["text_verbosity"], "high");
    assert_eq!(state["_disable_streaming_seed"], true);
    assert_eq!(state["lmstudio_load_mode"], "jit");
    assert_eq!(state["_stall_guards"], false);
    assert_eq!(state["_skill_nudge_interval"], 8);
    assert_eq!(state["run_budget_seconds"], 12.);
    assert_eq!(state["_empty_guard_enabled"], false);
}
#[test]
fn agent_constructor_precedes_config() {
    let s = start(
        json!({"run_budget_seconds":8,"config":{"agent":{"run_budget_seconds":3,"api_max_retries":"bad","text_verbosity":"other"}}}),
    );
    assert_eq!(s["run_budget_seconds"], 8.);
    assert_eq!(s["_api_max_retries"], 3);
    assert!(s["text_verbosity"].is_null());
    assert_eq!(s["_stall_guards"], true);
    assert_eq!(s["_disable_streaming"], false);
}
#[test]
fn agent_route_thresholds() {
    for (slug, enabled, expected) in [
        ("openai/GPT-5.5-pro", true, Some(0.85)),
        ("gpt-5.50", true, None),
        ("gpt-5.4-900k", true, None),
        ("gpt-6.3-astra", false, None),
        ("gpt-5.3-codex-spark", false, Some(0.7)),
        ("gpt-6-luna.1", true, Some(0.85)),
    ] {
        assert_eq!(
            compression_threshold_for_model(slug, "openai-codex", enabled),
            expected
        )
    }
    assert_eq!(
        compression_threshold_for_model("gpt-5.5", "openai", true),
        None
    );
    assert_eq!(
        compression_threshold_for_model("arcee/trinity-large-thinking", "openrouter", false),
        Some(0.75)
    );
}
#[test]
fn agent_compression_limits() {
    let c=parse_compression_config(&json!({"compression":{"threshold":"0.91","protect_first_n":-2,"proactive_prune_tokens":-1,"max_attempts":33,"threshold_tokens":null,"model_thresholds":{"abc":0.7,"bad":true},"prepare_ahead":"off"}}),"gpt-5.5","openai-codex",None).unwrap();
    assert_eq!(c["threshold"], 0.91);
    assert_eq!(c["max_attempts"], 10);
    assert_eq!(c["protect_first"], 0);
    assert_eq!(c["proactive_prune_tokens"], 0);
    assert_eq!(c["model_thresholds"], json!({"abc":0.7}));
    assert_eq!(c["prepare_ahead"], false);
    assert!(c["threshold_tokens"].is_null());
    let s = start(json!({"provider":"openai-codex","model":"gpt-5.5"}));
    assert_eq!(s["_compression_threshold_autoraised"]["to"], 0.85);
}
#[test]
fn agent_checkpoint_rejection() {
    for c in [
        json!({"checkpoint_required":true}),
        json!({"threshold":"NaN"}),
        json!({"protect_last_n":"x"}),
    ] {
        assert!(parse_compression_config(
            &json!({"compression":c}),
            "",
            "",
            Some("codex_app_server")
        )
        .is_err())
    }
}
#[test]
fn host_profile_retention() {
    assert!(
        retention_plan(&json!({"sessions":{"auto_prune":"false","retention_days":0}}))
            .unwrap()
            .is_none()
    );
    let plan = retention_plan(
        &json!({"sessions":{"auto_archive":true,"auto_archive_days":"1.5","auto_prune":true}}),
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.archive_idle_days, Some(1.5));
    assert_eq!(plan.min_interval_hours, 24);
    let p = plan.prune.unwrap();
    assert_eq!(p.retention_days, 90);
    assert!(p.vacuum);
    assert_eq!(p.min_vacuum_interval_days, 30);
}
#[test]
fn host_invalid_retention() {
    for days in [json!(-1), json!(0), json!(null), json!("invalid")] {
        assert!(
            retention_plan(&json!({"sessions":{"auto_prune":true,"retention_days":days}})).is_err()
        )
    }
    assert!(
        retention_plan(&json!({"sessions":{"auto_archive":true,"retention_days":null}}))
            .unwrap()
            .unwrap()
            .prune
            .is_none()
    );
}
#[test]
fn host_process_notifications() {
    let cfg = json!({"terminal":{"process_wait_auto_notify":false},"display":{"background_process_notifications":" OFF "}});
    assert_eq!(
        EffectiveConfig(&cfg).terminal_process_wait_auto_notify(),
        false
    );
    assert_eq!(
        EffectiveConfig(&Value::Null).terminal_process_wait_auto_notify(),
        true
    );
    assert!(!Delivery::from_config(&cfg, Some("on")).notifications_enabled);
    assert!(!Delivery::from_config(&Value::Null, Some("off")).notifications_enabled);
}
#[test]
fn host_hygiene() {
    let hs = hygiene_settings(
        &json!({"model":{"default":"","model":"other","context_length":"3000"},"compression":{"enabled":null}}),
    );
    assert_eq!(hs.model, "other");
    assert_eq!(hs.context_length, Some(3000));
    assert!(!hs.enabled);
    assert!(hygiene_settings(&Value::Null).enabled);
}
