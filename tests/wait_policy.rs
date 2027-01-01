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

mod breaker {
    use super::*;
    use amateras_agent::agent::{
        chat_completion_helpers::{
            check_stale_giveup, record_interrupted_provider_wait, resolve_nonstream_watchdogs,
        },
        chat_completion_nonstream::{RequestClient, RequestScope},
        chat_completion_wait_notice::{Clock, Deadlines},
    };
    use std::sync::{Arc, Mutex};
    struct Client(Value, Mutex<Vec<String>>);
    impl RequestClient for Client {
        fn dispatch(&self, _: &Value, scope: &RequestScope) -> Result<Value, String> {
            assert!(scope.active());
            self.1.lock().unwrap().push("sent".into());
            Ok(self.0.clone())
        }
        fn close(&self, s: &str) {
            self.1.lock().unwrap().push(s.into())
        }
    }
    fn call(response: Value, streak: &mut usize, limit: i64) -> Vec<String> {
        let client = Arc::new(Client(response, Mutex::new(Vec::new())));
        let request = NonStreamRequest {
            request: Value::Null,
            deadlines: Deadlines::default(),
        };
        let result = request.run_with_limit(client.clone(), streak, limit, || false, |_| {});
        let trace = client.1.lock().unwrap().clone();
        assert_eq!(result.is_ok(), trace.first().unwrap() == "sent");
        trace
    }
    #[test]
    fn blocks_before_dispatch() {
        let mut count = 5;
        assert_eq!(call(json!({}), &mut count, 5), ["stale_giveup"]);
        assert_eq!(count, 5);
        assert!(check_stale_giveup(4, 5).is_ok());
        assert!(check_stale_giveup(6, 5).is_err());
    }
    #[test]
    fn disabled_and_recovery() {
        let mut count = 9;
        assert_eq!(
            call(Value::Null, &mut count, 0),
            ["sent", "request_complete"]
        );
        assert_eq!(count, 9);
        assert_eq!(
            call(json!({}), &mut count, -1),
            ["sent", "request_complete"]
        );
        assert_eq!(count, 0);
    }
    #[test]
    fn interrupted_wait() {
        let mut n = 0;
        for (t, seen) in [(29.99, false), (30., true), (100., true)] {
            assert!(!record_interrupted_provider_wait(&mut n, t, seen));
        }
        assert!(record_interrupted_provider_wait(&mut n, 30., false));
        assert_eq!(n, 1);
        n = usize::MAX;
        assert!(record_interrupted_provider_wait(&mut n, 60., false));
        assert_eq!(n, usize::MAX);
    }
    #[test]
    fn reconnect_lifecycle_is_not_progress() {
        let mut clock = Clock {
            call_start: 100.,
            retry_started: Some(120.),
            ..Default::default()
        };
        let mut d = Deadlines {
            ttfb_timeout: Some(10.),
            idle_timeout: Some(3.),
            stale_timeout: 60.,
            ..Default::default()
        };
        assert_eq!(d.expired(clock, 30.), None);
        assert_eq!(d.expired(clock, 31.), Some(("TTFB", 30.)));
        clock.last_event = Some(124.);
        assert_eq!(d.expired(clock, 35.), None);
        d.progress_timeout = 15.;
        assert_eq!(d.expired(clock, 36.), Some(("first progress", 35.)));
        clock.retry_started = None;
        clock.last_progress = Some(124.);
        assert_eq!(d.expired(clock, 60.1), Some(("stream idle", 27.)));
        clock.last_event = Some(159.);
        assert_eq!(d.expired(clock, 60.1), Some(("wall-clock stale", 60.)));
    }
    #[test]
    fn typed_limits() {
        let env = BTreeMap::from([("AMATERAS_CODEX_TTFB_MAX_SECONDS".into(), "15".into())]);
        let keys = BTreeSet::new();
        let mut p = policy(&Value::Null, &env, &keys);
        let cfg = json!({"effort":"high"});
        p.reasoning = &cfg;
        let wd = resolve_nonstream_watchdogs(&p, &Value::Null).unwrap();
        assert!(!wd.ttfb_enabled && !wd.idle_enabled);
        p.codex_responses = true;
        let wd = resolve_nonstream_watchdogs(&p, &json!({"input":"abcd".repeat(12000)})).unwrap();
        assert_eq!(wd.ttfb_timeout, 300.);
        assert!(wd.est_tokens > 10000);
        assert_eq!(wd.idle_timeout, 300.);
    }
}
