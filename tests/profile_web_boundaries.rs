use amateras_agent::{
    agent::transports::TransportRegistry,
    plugins::{
        __init__::{refresh_model_providers, PluginChoice},
        web::{_common::*, exa::__init__::register},
    },
    providers::{Registries, ADOPTED_PROVIDERS},
    tools::mcp::handlers::render_call_tool_result,
    utils::{env, text::*, url_safety::*, urls},
};
use serde_json::json;
#[test]
fn profiles_isolate_home_and_worker() {
    let mut pool = Registries::default();
    let mut choice = PluginChoice {
        enabled: ADOPTED_PROVIDERS.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    let custom = ["work".to_string()];
    let reg = refresh_model_providers(&mut pool, "one", false, &choice, &custom).unwrap();
    assert_eq!(reg.bundled_profiles().len(), 7);
    for name in ADOPTED_PROVIDERS {
        assert_eq!(reg.provider_source(name), Some("bundled"))
    }
    assert_eq!(reg.provider_source("work"), Some("bundled"));
    let gen = reg.registry_generation();
    choice.disabled.insert("bedrock".into());
    let locked = refresh_model_providers(&mut pool, "one", true, &choice, &custom).unwrap();
    assert!(locked.get_provider_profile("work").is_none());
    assert!(locked.get_provider_profile("bedrock").is_none());
    assert_ne!(locked.registry_generation(), gen);
    assert!(pool
        .refresh("one", false, |_| Err("failed".into()))
        .is_err());
    assert_eq!(pool.get("one", false).unwrap().registry_generation(), gen);
    refresh_model_providers(&mut pool, "two", false, &choice, &[]).unwrap();
    pool.forget_home("one");
    assert!(pool.get("two", false).is_some());
    assert!(pool.get("one", true).is_none());
    assert!(pool.get("one", false).is_none());
}
#[test]
fn profiles_transport_and_settings() {
    let registry = TransportRegistry::bundled();
    assert_eq!(
        registry.registered_api_modes(),
        ["anthropic_messages", "chat_completions", "codex_responses"].into()
    );
    assert!(registry.get_transport("missing").is_none());
    assert!(env::is_truthy_value(&json!(" ON "), false));
    assert!(urls::same_base_url_origin(
        "https://test.example:443/a",
        "https://test.example/b"
    ));
    assert!(!urls::base_url_host_matches(
        "https://notexample.com",
        "example.com"
    ));
    let schema = register().get_setup_schema();
    assert_eq!(schema["env_vars"][0]["key"], "EXA_API_KEY");
    assert_eq!(schema["web_tier"], "paid");
}
#[test]
fn profiles_tool_output() {
    assert_eq!(sanitize_display_text("\u{1b}[31mt\r\nx\ry\u{7}"), "t\nx\ny");
    assert_eq!(strip_tool_metadata_text("x\u{e0041}y\u{202e}z"), "xyz");
    let v=render_call_tool_result(&json!({"structuredContent":{"\u{e0041}title":["a\u{e0041}b"]},"_meta":{"api_\u{e0041}key":"hidden"}})).unwrap();
    assert_eq!(v["result"]["title"][0], "ab");
    assert!(!v.to_string().contains("hidden"));
    assert!(render_call_tool_result(&json!({"structuredContent":{"a":1,"a\u{e0041}":2}})).is_err());
}
struct Client(Vec<String>, Vec<String>);
impl PinnedGet for Client {
    type Body = String;
    type Error = ();
    fn get(&mut self, target: &PinnedTarget) -> Result<Hop<String>, ()> {
        assert_eq!(target.addresses()[0].ip().to_string(), "8.8.8.8");
        self.0.push(target.url().into());
        Ok(match self.1.pop() {
            Some(location) => Hop::Redirect(location),
            None => Hop::Response("ok".into()),
        })
    }
}
#[test]
fn web_redirects_pin_each_hop() {
    let resolver = |_: &str, _| Ok(vec!["8.8.8.8".parse().unwrap()]);
    let fetch = |c: &mut Client, n| {
        guarded_get(
            "https://example.com/a",
            &UrlPolicy::default(),
            &resolver,
            n,
            c,
        )
    };
    let mut c = Client(vec![], vec!["/b".into()]);
    assert_eq!(fetch(&mut c, 1), Ok("ok".into()));
    assert_eq!(c.0[1], "https://example.com/b");
    for (loc, n, err) in [
        ("/a", 2, FetchError::RedirectLoop),
        ("/b", 0, FetchError::TooManyRedirects),
        ("http://example.com/b", 1, FetchError::Downgrade),
    ] {
        let mut c = Client(vec![], vec![loc.into()]);
        assert_eq!(fetch(&mut c, n), Err(err));
        assert_eq!(c.0.len(), 1);
    }
}
#[test]
fn web_recheck_same_host() {
    let calls = std::cell::Cell::new(false);
    let resolver = |_: &str, _| {
        Ok(vec![if calls.replace(true) {
            "127.0.0.1"
        } else {
            "8.8.8.8"
        }
        .parse()
        .unwrap()])
    };
    let mut c = Client(vec![], vec!["/b".into()]);
    assert!(matches!(
        guarded_get(
            "https://example.com/a",
            &UrlPolicy::default(),
            &resolver,
            3,
            &mut c
        ),
        Err(FetchError::Policy(_))
    ));
    assert_eq!(c.0.len(), 1);
}
#[test]
fn web_interrupt_and_results() {
    let urls = ["https://example.com".into()];
    assert_eq!(
        run_extract("test", &urls, true, || panic!())[0]["error"],
        "Interrupted"
    );
    assert_eq!(run_search("test", true, || panic!())["success"], false);
    assert!(
        !run_search("test", false, || Err(Failure::Request("API_KEY=private")))
            .to_string()
            .contains("private")
    );
    assert_eq!(http_status_detail(503, " "), "HTTP 503");
    let rows = titled_rows(
        &[
            json!({"url":"http://127.0.0.1"}),
            json!({"url":"https://example.com","info":"abc"}),
        ],
        "info",
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["position"], 1);
    assert_eq!(rows[0]["description"], "abc");
    assert_eq!(
        with_origin_status(json!({"content":"keep"}), 404, None)["content"],
        "keep"
    );
    assert_eq!(
        keyless_variant_schema("test", "KEY", "https://example.com", "free", "paid")["variants"][0]
            ["env_vars"][0]["key"],
        "KEY"
    );
}
