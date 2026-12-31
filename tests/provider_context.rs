use amateras_agent::agent::{
    backend_identity::{BackendIdentity, FailureScope},
    credential_auth_recovery::{Action, Episode},
    credential_persistence,
    credential_pool::{entries::Entry, pool::Pool},
    credential_pool_errors::Kind,
    credential_pool_model_cooldowns::Cooldowns,
    credential_pool_selection::Strategy,
    credential_pool_timestamps,
    error_classifier::classify_api_error,
    fast_mode::{parse_exact_service_tier, Window},
    provider_error_resets, rate_limit_tracker,
    turn_api_request::build_api_request,
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
const BASE: &str = "https://local.invalid/v1";
fn entry(id: &str) -> Entry {
    Entry::load(
        &json!({"id":id,"source":"manual:test","base_url":BASE,"api_key":"not-stored"}),
        true,
    )
    .unwrap()
}
#[test]
fn model_projection_preserves_original_and_excludes_examples() {
    let tool = json!({"type":"function","function":{"name":"lookup","parameters":{"properties":{"n":{"type":["null","integer"],"enum":[1,null,""]},"x":{"type":"string","anyOf":[{"properties":{"name":{}}},{"type":"null"}]},"nested":{"items":{"enum":[false,true]}}},"required":["n","stale"],"examples":[{"type":"sample"}]}}});
    let body = build_api_request(
        &[json!({"role":"user","content":"hello"})],
        std::slice::from_ref(&tool),
        &json!({"model":"custom/k3.1"}),
    )
    .unwrap();
    let schema = &body["tools"][0]["function"]["parameters"];
    assert_eq!(schema["properties"]["x"]["required"], json!([]));
    assert_eq!(schema["properties"]["n"]["enum"], json!([1]));
    assert_eq!(schema["properties"]["nested"]["items"]["type"], "boolean");
    assert_eq!(schema["required"], json!(["n"]));
    assert_eq!(schema["examples"], json!([{"type":"sample"}]));
    assert_eq!(tool["function"]["parameters"]["required"][1], "stale")
}
#[test]
fn reasoning_is_clamped_by_capability() {
    let mut options = json!({"model":"m","provider":"lmstudio","lmstudio_reasoning_options":["off","on"],"reasoning_config":{"effort":"high"}});
    let request =
        |o: &Value| build_api_request(&[json!({"role":"user","content":"hi"})], &[], o).unwrap();
    assert!(request(&options).get("reasoning_effort").is_none());
    options["reasoning_config"]["enabled"] = json!(false);
    assert_eq!(request(&options)["reasoning_effort"], "none");
    options["reasoning_effort"] = json!("low");
    assert_eq!(request(&options)["reasoning_effort"], "low");
}
#[test]
fn bounded_window_is_not_renewed_by_a_retry() {
    let mut window = Window::default();
    let now = Instant::now();
    let opts = json!({"model":"model","service_tier":"cold","fast_auto_seconds":2,"profile":{"supports_fast_mode":true}});
    window.begin_turn(&opts, &[], now);
    let request = |w: &Window, s| {
        build_api_request(&[], &[], &w.apply(&opts, now + Duration::from_secs(s))).unwrap()
    };
    assert_eq!(request(&window, 1)["service_tier"], "priority");
    assert!(request(&window, 2).get("service_tier").is_none());
    window.begin_turn(&opts, &[json!({"role":"user"})], now);
    assert!(request(&window, 0).get("service_tier").is_none());
    assert!(parse_exact_service_tier("cheap").is_err());
    assert_eq!(parse_exact_service_tier(" On "), Ok("priority"));
    assert!(amateras_agent::agent::fast_mode::fast_mode_unprovisioned(
        429,
        &json!({"Anthropic-Fast-Input-Tokens-Limit":"0"}),
        &json!({"speed":"fast"})
    ))
}
#[test]
fn vendor_duration_and_account_limit_precedence() {
    let now = 1000.;
    assert_eq!(provider_error_resets::duration("2m1s500ms"), Some(121.5));
    for s in ["-3s", "2m 3s", "1:23", "NaN", "1s.5ms"] {
        assert!(provider_error_resets::duration(s).is_none())
    }
    let h = json!({"Anthropic-Ratelimit-Unified-Status":"rejected","anthropic-ratelimit-unified-5h-reset":"1500","anthropic-ratelimit-unified-7d-reset":1250});
    assert_eq!(provider_error_resets::vendor_reset(&h, now), Some(1250.));
    let headers = json!({"x-ratelimit-limit-requests":100,"X-Ratelimit-Remaining-Requests":"9","x-ratelimit-reset-requests":"12s"});
    let state = rate_limit_tracker::parse(&headers, "test", now).unwrap();
    assert_eq!(state.report(1004.)["windows"]["requests"]["resets_in"], 8.);
    let err = classify_api_error(
        &json!({"status_code":429,"message":"rate limit","headers":headers}),
        "test",
        "m",
        now,
    );
    assert_eq!(err.error_context["reset_at"], 1012.);
    assert_eq!(
        err.error_context["rate_limits"]["windows"]["requests"]["warning"],
        true
    );
}
#[test]
fn borrowed_rows_remove_nested_secrets_and_keep_only_change_marker() {
    let raw = json!({"source":"env:EXAMPLE","accessToken":"opaque","nested":[{"api-key":"value","clientSecret":"private","token_type":"Bearer"}]});
    let safe = credential_persistence::sanitize_borrowed(&raw, "custom");
    assert!(!safe.to_string().contains("private"));
    assert_eq!(safe["nested"][0]["token_type"], "Bearer");
    assert_eq!(safe["secret_fingerprint"].as_str().unwrap().len(), 23);
    assert_eq!(
        credential_persistence::sanitize_borrowed(&safe, "custom"),
        safe
    );
    assert!(credential_pool_timestamps::singleton_predates_entry(
        &json!({"last_refresh":"2024-01-01T00:00:00Z"}),
        &json!({"last_refresh":1704067201000u64})
    ))
}
#[test]
fn no_cross_route_reuse() {
    let a = BackendIdentity::new("one", "M", BASE);
    let b = BackendIdentity::new("two", "m", &format!("{BASE}/"));
    assert!(a.same(&b, FailureScope::Model, |_| false));
    assert!(!a.same(&b, FailureScope::Model, |_| true));
    assert!(!a.same(&b, FailureScope::Credential, |_| false));
    let p = Pool::new("one", vec![entry("a")], 1, Strategy::FillFirst).unwrap();
    assert!(p.peek("https://other.invalid", "m", 1., 0).is_none());
}
#[test]
fn leases_reserve_exclusive_capacity_and_release_on_drop() {
    let p = Pool::new(
        "test",
        vec![entry("a"), entry("b")],
        1,
        Strategy::RoundRobin,
    )
    .unwrap();
    let a = p.acquire(BASE, "m", 100., 0).unwrap();
    assert_eq!(a.id(), "a");
    let b = p.acquire(BASE, "m", 100., 0).unwrap();
    assert_eq!(b.id(), "b");
    let other = p.clone();
    assert!(
        std::thread::spawn(move || other.acquire(BASE, "m", 100., 0).is_none())
            .join()
            .unwrap()
    );
    assert!(!p.reset_status("a", 101.));
    drop(a);
    b.fail(429, "rate_limit", &json!({"reset_at":500}), 100.);
    assert_eq!(p.peek(BASE, "m", 101., 0).as_deref(), Some("a"));
    assert_eq!(p.logins(Some("a"), 101.)[1]["state"], "rate_limited");
    assert!(p.reset_status("b", 102.));
    assert_eq!(p.status(103.)[1]["request_count"], 1);
    assert!(!json!(p.status(103.)).to_string().contains("not-stored"))
}
#[test]
fn model_deadlines_keep_kind_and_latest_deadline() {
    let mut c = Cooldowns::default();
    for (until, kind) in [(120, "transient"), (125, "window"), (112, "quota")] {
        c.merge(&json!({"model_cooldowns":{"m":until},"model_cooldown_kinds":{"m":kind}}))
    }
    assert_eq!(c.snapshot(100.)["model_cooldown_kinds"]["m"], "window");
    let p = Pool::new("test", vec![entry("a")], 1, Strategy::LeastUsed).unwrap();
    p.acquire(BASE, "m", 100., 0)
        .unwrap()
        .defer_model(Kind::Window, 150., 100., false);
    assert!(p.peek(BASE, "m", 101., 0).is_none());
    assert!(p.peek(BASE, "other", 101., 0).is_some());
    assert!(p.peek(BASE, "m", 150., 0).is_some())
}
#[test]
fn bounded_refresh_resets_after_idle() {
    let mut e = Episode::default();
    for expected in [Action::Refresh, Action::Refresh, Action::Stop] {
        assert_eq!(e.next("p", "a", 0., false, false), expected)
    }
    for expected in [
        Action::Wait(5),
        Action::Wait(15),
        Action::Wait(30),
        Action::Stop,
    ] {
        assert_eq!(e.next("p", "a", 0., false, true), expected)
    }
    assert_eq!(e.next("p", "a", 121., false, false), Action::Refresh)
}

#[test]
fn transport_proxy_and_affinity_do_not_escape_route() {
    use amateras_agent::agent::{
        opencode_affinity::headers, process_bootstrap::network_policy, proxy_bypass as proxy,
    };
    let env = std::collections::BTreeMap::from([
        ("HTTPS_PROXY".into(), "proxy".into()),
        (
            "NO_PROXY".into(),
            "127.0.0.0/8,.example.test:8443,2001:db8::/32".into(),
        ),
    ]);
    for host in [
        "https://[::1]:8765",
        "https://localhost",
        "https://sub.example.test:8443/api",
        "https://[2001:db8::5]:80",
    ] {
        assert!(network_policy(host, &env).proxy.is_none(), "{host}")
    }
    for host in [
        "https://badexample.test:8443",
        "https://example.test:9443",
        "https://[2001:abcd::10]",
    ] {
        assert_eq!(network_policy(host, &env).proxy, Some("proxy"))
    }
    let mut env = env;
    proxy::add_loopback(&mut env);
    let once = env.clone();
    proxy::add_loopback(&mut env);
    assert_eq!(env, once);
    assert!(headers("commandcode", "https://commandcode.ai.invalid", "s").is_none());
    let (_, key) = headers("commandcode", "https://api.commandcode.ai", "a\nb").unwrap();
    assert!(key.starts_with("sid-"));
    assert_eq!(key.len(), 68)
}
#[test]
fn switching_routes_keeps_inflight_clients_and_restores_primary() {
    use amateras_agent::agent::route_binding::Binding;
    let a = BackendIdentity::new("one", "m", BASE);
    let b = BackendIdentity::new("two", "n", BASE);
    let mut binding = Binding::new(a.clone(), 1, false);
    binding.routes.verdicts.disable_streaming = true;
    let (version, active) = binding.acquire();
    assert!(binding
        .install(version, b.clone(), true, |_| Err("refused".into()))
        .is_err());
    assert_eq!(binding.routes.visit(), 0);
    assert_eq!(binding.acquire().0, version);
    binding
        .install(version, b.clone(), true, |_| Ok(2))
        .unwrap();
    assert_eq!(*active, 1);
    assert!(!binding.routes.verdicts.disable_streaming);
    assert!(binding
        .install(version, a.clone(), false, |_| panic!("stale switch"))
        .is_err());
    binding.install(version + 1, a, false, |_| Ok(3)).unwrap();
    assert!(binding.routes.verdicts.disable_streaming);
    assert_eq!(binding.routes.visit(), 2);
    assert_eq!(binding.routes.failed(), 1)
}
#[test]
fn transport_capability_overrides_preserve_explicit_parameter_choice() {
    let mut settings = json!({"model":"vendor/gpt-5-mini","max_tokens":10});
    let r = build_api_request(&[], &[], &settings).unwrap();
    assert_eq!(r["max_completion_tokens"], 10);
    assert!(r.get("max_tokens").is_none());
    settings["model_override"] = json!({"max_tokens_param":"max_tokens"});
    assert_eq!(
        build_api_request(&[], &[], &settings).unwrap()["max_tokens"],
        10
    )
}
#[test]
fn transport_bound_refresh_rejects_stale_login_and_foreign_endpoint() {
    use amateras_agent::agent::{
        credential_pool_bound_refresh::can_adopt,
        credential_pool_plugin::{expiring, external_process_pool_key},
        custom_entry_pool::eligible,
    };
    let row = json!({"source":"manual:cli","provider":"alpha","base_url":"process://alpha","id":"account","last_refresh":60,"expires_at_ms":60000});
    let mut update = row.clone();
    update["last_refresh"] = json!(50);
    assert!(!can_adopt(&row, &update));
    update["last_refresh"] = json!(70);
    assert!(can_adopt(&row, &update));
    update["base_url"] = json!("process://beta");
    assert!(!can_adopt(&row, &update));
    assert!(expiring(&row, 1, None));
    let pool = Pool::new(
        "alpha",
        vec![Entry::load(&row, true).unwrap()],
        1,
        Strategy::RoundRobin,
    )
    .unwrap();
    assert_eq!(
        external_process_pool_key(&pool, "alpha", "m", 100.).as_deref(),
        Some("account")
    );
    assert!(external_process_pool_key(&pool, "beta", "m", 100.).is_none());
    let config = json!({"base_url":BASE,"key_env":"SPECIAL"});
    assert!(eligible(&config, "env:SPECIAL", BASE));
    assert!(!eligible(&config, "env:GLOBAL", BASE))
}
