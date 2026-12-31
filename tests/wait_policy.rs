use amateras_agent::{
    agent::{
        chat_completion_helpers::{cap_to_run_budget, cloud_stale_timeout},
        chat_completion_nonstream::NonStreamRequest,
        process_transport::Transport,
    },
    hermes_cli::timeouts::Timeouts,
    run_agent::WaitPolicy,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
fn policy<'a>(
    cfg: &'a Value,
    env: &'a BTreeMap<String, String>,
    keys: &'a BTreeSet<String>,
) -> WaitPolicy<'a> {
    WaitPolicy {
        timeouts: Timeouts {
            config: cfg,
            profile: &Value::Null,
            effective_user_config: cfg,
            provider: "demo",
            model: Some("test"),
            environment_keys: keys,
        },
        env,
        transport: Transport {
            local_endpoint: false,
            external_process: false,
        },
        remaining: None,
        codex_responses: false,
        openai_codex_backend: false,
        reasoning: &Value::Null,
    }
}
#[test]
fn stream_explicit_and_bedrock() {
    let cfg = json!({"providers":{"demo":{"stale_timeout_seconds":100,"models":{"test":{"stale_timeout_seconds":"8"}}}}});
    let req = json!({"modelId":"us.deepseek.r1-v1:0"});
    let env = BTreeMap::new();
    let keys = BTreeSet::new();
    let p = policy(&cfg, &env, &keys);
    assert_eq!(p.stream_stale(&req), 8.);
    assert_eq!(p.non_stream_stale(&req), Ok(8.));
    assert_eq!(cloud_stale_timeout(180., &req), 600.);
    assert_eq!(
        cloud_stale_timeout(
            180.,
            &json!({"modelId":"eu.anthropic.claude-opus-4-6-v1:0"})
        ),
        240.
    );
}
#[test]
fn stream_budget_and_override() {
    let keys = BTreeSet::new();
    let env = BTreeMap::new();
    let mut p = policy(&Value::Null, &env, &keys);
    p.remaining = Some(80.);
    let req = json!({"model":"o3"});
    assert_eq!(p.stream_stale(&req), 60.);
    assert_eq!(cap_to_run_budget(20., Some(10.)), 20.);
    let env = BTreeMap::from([("AMATERAS_STREAM_STALE_TIMEOUT".into(), "9".into())]);
    p.env = &env;
    assert_eq!(p.stream_stale(&req), 600.);
}
#[test]
fn stream_invalid_values() {
    let keys = BTreeSet::new();
    let env = BTreeMap::new();
    let cfg = json!({"providers":{"demo":{"stale_timeout_seconds":"inf"}}});
    assert_eq!(policy(&cfg, &env, &keys).stream_stale(&Value::Null), 180.);
}
#[test]
fn request_progress_and_hard_limit() {
    let env = BTreeMap::from([("AMATERAS_CODEX_HARD_TIMEOUT_SECONDS".into(), "500".into())]);
    let keys = BTreeSet::new();
    let mut p = policy(&Value::Null, &env, &keys);
    p.codex_responses = true;
    p.openai_codex_backend = true;
    let req = json!({"input":"a".repeat(400004)});
    let d = NonStreamRequest::planned(req, &p).unwrap().deadlines;
    assert_eq!(d.stale_timeout, 500.);
    assert_eq!(d.ttfb_timeout, Some(180.));
    assert!(d.idle_requires_progress);
    assert_eq!(d.progress_timeout, 300.);
}
#[test]
fn request_local_and_strict() {
    let keys = BTreeSet::new();
    let env = BTreeMap::new();
    let mut p = policy(&Value::Null, &env, &keys);
    p.codex_responses = true;
    p.transport.local_endpoint = true;
    let d = NonStreamRequest::planned(Value::Null, &p)
        .unwrap()
        .deadlines;
    assert_eq!(d.ttfb_timeout, Some(900.));
    assert!(d.stale_timeout.is_infinite());
    let env = BTreeMap::from([
        ("AMATERAS_CODEX_TTFB_TIMEOUT_SECONDS".into(), "4".into()),
        ("AMATERAS_CODEX_TTFB_STRICT".into(), "yes".into()),
        (
            "AMATERAS_CODEX_EVENT_STALE_TIMEOUT_SECONDS".into(),
            "0".into(),
        ),
    ]);
    p.env = &env;
    p.transport.local_endpoint = false;
    let d = NonStreamRequest::planned(json!({"input":"a".repeat(90000)}), &p)
        .unwrap()
        .deadlines;
    assert_eq!(d.ttfb_timeout, Some(4.));
    assert_eq!(d.idle_timeout, None);
}
#[test]
fn request_output_and_effort() {
    let keys = BTreeSet::new();
    let env = BTreeMap::new();
    let mut p = policy(&Value::Null, &env, &keys);
    let req = json!({"extra_body":{"max_output_tokens":65536}});
    assert_eq!(p.non_stream_stale(&req), Ok(180.));
    let cfg = json!({"effort":"max"});
    p.reasoning = &cfg;
    p.codex_responses = true;
    assert_eq!(p.non_stream_stale(&req), Ok(600.));
    p.remaining = Some(200.);
    assert_eq!(p.non_stream_stale(&req), Ok(100.));
}
