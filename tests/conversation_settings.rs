use amateras_agent::{
    agent::{
        chat_completion_helpers::provider_preferences_for_agent,
        fast_mode::Window,
        transports::{
            base::ProviderTransport,
            chat_completions::{pareto_score, ChatCompletionsTransport},
            codex::CodexTransport,
        },
        turn_api_request::build_api_request,
    },
    amateras_constants::*,
    gateway::session_worker_construct::routing_agent_kwargs,
};
use serde_json::{json, Value};
fn history() -> [Value; 1] {
    [json!({"role":"user","content":"hello"})]
}
#[test]
fn model_parse() {
    for x in [
        json!(false),
        json!("none"),
        json!(" FALSE "),
        json!({"enabled":false,"effort":"high"}),
    ] {
        assert_eq!(parse_reasoning_effort(&x), Some(json!({"enabled":false})))
    }
    for x in [
        json!(true),
        json!("hgih"),
        json!({"effort":false}),
        Value::Null,
    ] {
        assert!(parse_reasoning_effort(&x).is_none())
    }
    assert_eq!(
        parse_reasoning_effort(&json!({"effort":" relay "})).unwrap()["effort"],
        "relay"
    );
}
#[test]
fn model_order() {
    let v = canonical_model_variants("openrouter/anthropic/x.4.5");
    assert_eq!(v[0], "openrouter/anthropic/x.4.5");
    assert!(v.contains(&"anthropic/x-4.5".to_owned()));
    assert_eq!(
        v.iter().collect::<std::collections::HashSet<_>>().len(),
        v.len()
    );
    let cfg = json!({"model":{"default":"vendor/x-4.5"},"agent":{"reasoning_effort":"medium","reasoning_overrides":{"x-4-5":"high","vendor/x-4.5":false}}});
    assert_eq!(
        resolve_reasoning_config(&cfg, "").unwrap()["enabled"],
        false
    );
    assert_eq!(
        resolve_reasoning_config(&cfg, "x-4-5").unwrap()["effort"],
        "high"
    );
    assert_eq!(
        resolve_reasoning_config(&cfg, "y").unwrap()["effort"],
        "medium"
    );
    assert_eq!(
        resolve_per_model_reasoning_effort("x-4.5", &json!({"my-route/other/x-4-5":"low"}))
            .unwrap()["effort"],
        "low"
    );
}
#[test]
fn model_chat_settings() {
    let options = json!({"model":"x","stream":true,"config":{"model":{"streaming":"off"},"agent":{"reasoning_effort":"high","reasoning_overrides":{"x":false}}}});
    let r = build_api_request(&history(), &[], &options).unwrap();
    assert_eq!(r["stream"], false);
    assert!(r.get("stream_options").is_none());
    assert_eq!(r["reasoning_effort"], "none");
    assert_eq!(
        ChatCompletionsTransport
            .build_kwargs("y", &history(), None, &options)
            .unwrap()["reasoning_effort"],
        "high"
    );
}
#[test]
fn model_codex_settings() {
    let mut options = json!({"supports_reasoning":true,"config":{"agent":{"text_verbosity":" High ","reasoning_effort":"medium"}}});
    let build = |p: &Value| {
        CodexTransport
            .build_kwargs("gpt-5.4", &history(), None, p)
            .unwrap()
    };
    let r = build(&options);
    assert_eq!(r["text"]["verbosity"], "high");
    assert_eq!(r["reasoning"]["effort"], "medium");
    options["provider"] = json!("xai");
    options["reasoning_config"] = json!({"enabled":false});
    let r = build(&options);
    assert!(r.get("text").is_none() && r.get("reasoning").is_none());
}
#[test]
fn model_fast_window() {
    let p = json!({"config":{"agent":{"service_tier":"auto","fast_auto_seconds":3}}});
    let mut w = Window::default();
    let t = std::time::Instant::now();
    w.begin_turn(&p, &[], t);
    assert_eq!(w.apply(&p, t)["service_tier"], "priority");
    assert!(w.apply(&p, t + std::time::Duration::from_secs(3))["service_tier"].is_null());
}
fn route() -> Value {
    json!({"provider":"openrouter","model":"openrouter/pareto-code","config":{"openrouter":{"min_coding_score":"0.75"},"provider_routing":{"sort":" Price ","require_parameters":true,"order":["first"],"models":{"pareto-code":{"order":[],"only":["second"],"headers":{"key":"hidden"},"data_collection":"deny"}}}}})
}
#[test]
fn route_pins() {
    let p = route();
    let r = provider_preferences_for_agent(&p, "openrouter/pareto-code");
    assert_eq!(
        r,
        json!({"only":["second"],"sort":"price","require_parameters":true,"data_collection":"deny"})
    );
    let r = provider_preferences_for_agent(&p, "other");
    assert_eq!(r["order"], json!(["first"]));
    assert!(r.get("only").is_none());
}
#[test]
fn route_wire() {
    let mut p = route();
    let r = build_api_request(&history(), &[], &p).unwrap();
    assert_eq!(r["plugins"][0]["min_coding_score"], 0.75);
    assert!(!r.to_string().contains("hidden"));
    let build = |p: &Value| {
        ChatCompletionsTransport
            .build_kwargs("openrouter/pareto-code", &history(), None, p)
            .unwrap()
    };
    assert_eq!(build(&p)["extra_body"]["provider"], r["provider"]);
    p["base_url"] = json!("https://openrouter.ai.example.org/v1");
    assert!(build(&p).get("extra_body").is_none());
    p["base_url"] = json!("https://openrouter.ai/api/v1");
    assert!(build(&p)["extra_body"]["provider"].is_object());
}
#[test]
fn route_validation() {
    for v in [json!("NaN"), json!(-1), json!(1.5), json!("")] {
        assert_eq!(pareto_score(&v), None)
    }
    let p = json!({"provider_sort":"bad","providers_allowed":[{"key":"x"}],"provider_data_collection":"other","provider_require_parameters":"false"});
    assert_eq!(provider_preferences_for_agent(&p, "x"), json!({}));
    for n in [0., 1.] {
        let k = routing_agent_kwargs(&json!({"openrouter":{"min_coding_score":n}})).unwrap();
        assert_eq!(k["openrouter_min_coding_score"], n)
    }
}
