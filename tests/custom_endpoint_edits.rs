use amateras_agent::hermes_cli::web_routers::config_env::{
    endpoint_id, endpoint_models, EndpointEdit, EndpointState,
};
use serde_json::{json, Value};
fn state(cfg: Value) -> EndpointState {
    EndpointState {
        config: cfg,
        ..Default::default()
    }
}
fn update(s: &EndpointState, extra: Value) -> Result<EndpointEdit, u16> {
    let mut body = json!({"name":"Example","model":"small","base_url":"https://example.org/v1"});
    body.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    s.change("upsert_custom_endpoint", "", &body)
}
mod names {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(endpoint_id(""), "custom")
    }
    #[test]
    fn trim() {
        assert_eq!(endpoint_id(" --abc_ "), "abc")
    }
    #[test]
    fn mixed() {
        assert_eq!(endpoint_id("My Entry"), "my-entry")
    }
    #[test]
    fn port() {
        assert_eq!(endpoint_id("localhost:9000"), "localhost-9000")
    }
    #[test]
    fn version() {
        assert_eq!(endpoint_id("a.b/v2"), "a-b-v2")
    }
    #[test]
    fn underscores() {
        assert_eq!(endpoint_id("a_b"), "a_b")
    }
    #[test]
    fn hyphens() {
        assert_eq!(endpoint_id("a--b"), "a--b")
    }
    #[test]
    fn unicode() {
        assert_eq!(endpoint_id("東京"), "custom")
    }
    #[test]
    fn space() {
        assert_eq!(endpoint_id(" X   Y "), "x-y")
    }
}

mod catalog {
    use super::*;
    #[test]
    fn missing() {
        assert_eq!(json!(endpoint_models(&json!({}))), json!([]))
    }
    #[test]
    fn default_name() {
        assert_eq!(
            json!(endpoint_models(&json!({"default_model":"m"}))),
            json!(["m"])
        )
    }
    #[test]
    fn alias() {
        assert_eq!(
            json!(endpoint_models(&json!({"defaultModel":"m"}))),
            json!(["m"])
        )
    }
    #[test]
    fn first() {
        assert_eq!(
            json!(endpoint_models(
                &json!({"model":"x","models":["y","x","z"]})
            )),
            json!(["x", "y", "z"])
        )
    }
    #[test]
    fn dedup() {
        assert_eq!(
            json!(endpoint_models(&json!({"models":[" a ","a","b",""]}))),
            json!(["a", "b"])
        )
    }
    #[test]
    fn map() {
        assert_eq!(
            json!(endpoint_models(
                &json!({"model":"b","models":{"b":{},"a":{}}})
            )),
            json!(["b", "a"])
        )
    }
    #[test]
    fn bad() {
        assert_eq!(
            json!(endpoint_models(&json!({"models":["m",null,2]}))),
            json!(["m"])
        )
    }
}

mod validation {
    use super::*;
    #[test]
    fn missing_name() {
        let s = state(json!({}));
        assert_eq!(update(&s, json!({"name":" "})).err(), Some(400));
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn empty_url() {
        let s = state(json!({}));
        assert_eq!(update(&s, json!({"base_url":" "})).err(), Some(400));
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn empty_model() {
        let s = state(json!({}));
        assert_eq!(update(&s, json!({"model":" "})).err(), Some(400));
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn invalid_mode() {
        let s = state(json!({}));
        assert_eq!(update(&s, json!({"api_mode":"legacy"})).err(), Some(400));
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn plain() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"base_url":"http://example.org"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn user() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"base_url":"https://name:pass@example.org"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn query() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"base_url":"https://example.org?a=1"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn fragment() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"base_url":"https://example.org/#token"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn port() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"base_url":"https://example.org:0"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn bad_port() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"base_url":"https://example.org:99999"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn scheme() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"base_url":"ftp://example.org"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn relative() {
        let s = state(json!({}));
        assert_eq!(update(&s, json!({"base_url":"/v1"})).err(), Some(400));
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn space() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"base_url":"https://example.org/a b"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn masked() {
        let s = state(json!({}));
        assert_eq!(update(&s, json!({"api_key":"***"})).err(), Some(400));
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn preview() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"api_key":"abcd...wxyz"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn reference() {
        let s = state(json!({}));
        assert_eq!(update(&s, json!({"api_key":"${TOKEN}"})).err(), Some(400));
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn redacted() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"api_key":"«redacted:***»"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
    #[test]
    fn control() {
        let s = state(json!({}));
        assert_eq!(
            update(&s, json!({"api_key":"first\nsecond"})).err(),
            Some(400)
        );
        assert_eq!(s.config, json!({}))
    }
}

mod bound {
    use super::*;
    #[test]
    fn field_env() {
        let s = state(
            json!({"providers":{"example":{"base_url":"https://old.example","key_env":"old"}}}),
        );
        assert_eq!(update(&s, json!({})).err(), Some(400));
        let edit = update(&s, json!({"api_key":""})).unwrap();
        assert!(edit.config["providers"]["example"].get("key_env").is_none());
        assert!(edit.key.is_none())
    }
    #[test]
    fn field_plain() {
        let s = state(
            json!({"providers":{"example":{"base_url":"https://old.example","api_key":"old"}}}),
        );
        assert_eq!(update(&s, json!({})).err(), Some(400));
        let edit = update(&s, json!({"api_key":""})).unwrap();
        assert!(edit.config["providers"]["example"].get("api_key").is_none());
        assert!(edit.key.is_none())
    }
    #[test]
    fn field_camel_plain() {
        let s = state(
            json!({"providers":{"example":{"base_url":"https://old.example","apiKey":"old"}}}),
        );
        assert_eq!(update(&s, json!({})).err(), Some(400));
        let edit = update(&s, json!({"api_key":""})).unwrap();
        assert!(edit.config["providers"]["example"].get("apiKey").is_none());
        assert!(edit.key.is_none())
    }
    #[test]
    fn field_camel_env() {
        let s = state(
            json!({"providers":{"example":{"base_url":"https://old.example","keyEnv":"old"}}}),
        );
        assert_eq!(update(&s, json!({})).err(), Some(400));
        let edit = update(&s, json!({"api_key":""})).unwrap();
        assert!(edit.config["providers"]["example"].get("keyEnv").is_none());
        assert!(edit.key.is_none())
    }
    #[test]
    fn field_alt() {
        let s = state(
            json!({"providers":{"example":{"base_url":"https://old.example","api_key_env":"old"}}}),
        );
        assert_eq!(update(&s, json!({})).err(), Some(400));
        let edit = update(&s, json!({"api_key":""})).unwrap();
        assert!(edit.config["providers"]["example"]
            .get("api_key_env")
            .is_none());
        assert!(edit.key.is_none())
    }
    #[test]
    fn field_camel_alt() {
        let s = state(
            json!({"providers":{"example":{"base_url":"https://old.example","apiKeyEnv":"old"}}}),
        );
        assert_eq!(update(&s, json!({})).err(), Some(400));
        let edit = update(&s, json!({"api_key":""})).unwrap();
        assert!(edit.config["providers"]["example"]
            .get("apiKeyEnv")
            .is_none());
        assert!(edit.key.is_none())
    }
    #[test]
    fn field_headers() {
        let s = state(
            json!({"providers":{"example":{"base_url":"https://old.example","extra_headers":"old"}}}),
        );
        assert_eq!(update(&s, json!({})).err(), Some(400));
        let edit = update(&s, json!({"api_key":""})).unwrap();
        assert!(edit.config["providers"]["example"]
            .get("extra_headers")
            .is_none());
        assert!(edit.key.is_none())
    }
    #[test]
    fn field_camel_headers() {
        let s = state(
            json!({"providers":{"example":{"base_url":"https://old.example","extraHeaders":"old"}}}),
        );
        assert_eq!(update(&s, json!({})).err(), Some(400));
        let edit = update(&s, json!({"api_key":""})).unwrap();
        assert!(edit.config["providers"]["example"]
            .get("extraHeaders")
            .is_none());
        assert!(edit.key.is_none())
    }
    #[test]
    fn field_command() {
        let s = state(
            json!({"providers":{"example":{"base_url":"https://old.example","key_cmd":"old"}}}),
        );
        assert_eq!(update(&s, json!({})).err(), Some(400));
        let edit = update(&s, json!({"api_key":""})).unwrap();
        assert!(edit.config["providers"]["example"].get("key_cmd").is_none());
        assert!(edit.key.is_none())
    }
    #[test]
    fn field_camel_command() {
        let s = state(
            json!({"providers":{"example":{"base_url":"https://old.example","keyCmd":"old"}}}),
        );
        assert_eq!(update(&s, json!({})).err(), Some(400));
        let edit = update(&s, json!({"api_key":""})).unwrap();
        assert!(edit.config["providers"]["example"].get("keyCmd").is_none());
        assert!(edit.key.is_none())
    }
}

mod key_change {
    use super::*;
    #[test]
    fn same() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        let e = update(&s, json!({})).unwrap();
        assert!(e.key.is_none());
        assert_eq!(
            e.config["providers"]["example"]["extra_headers"]["X"],
            "old"
        )
    }
    #[test]
    fn default_port() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        assert!(update(&s, json!({"base_url":"https://example.org:443/v2"})).is_ok())
    }
    #[test]
    fn port() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        assert_eq!(
            update(&s, json!({"base_url":"https://example.org:444/v2"})).err(),
            Some(400)
        )
    }
    #[test]
    fn rotation() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        let e = update(&s, json!({"api_key":" next " })).unwrap();
        assert_eq!(
            e.key,
            Some(("AMATERAS_CUSTOM_EXAMPLE".into(), Some("next".into())))
        );
        assert!(!e.config.to_string().contains("next"))
    }
    #[test]
    fn move_host() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        let e = update(
            &s,
            json!({"base_url":"https://new.example","api_key":"new"}),
        )
        .unwrap();
        assert!(e.config["providers"]["example"]
            .get("extra_headers")
            .is_none())
    }
    #[test]
    fn clear() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        assert_eq!(
            update(&s, json!({"api_key":""})).unwrap().key,
            Some(("AMATERAS_CUSTOM_EXAMPLE".into(), None))
        )
    }
    #[test]
    fn shared() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        s.config["providers"]["other"] =
            json!({"base_url":"https://other.org","key_env":"AMATERAS_CUSTOM_EXAMPLE"});
        assert_eq!(update(&s, json!({"api_key":"new"})).err(), Some(409))
    }
    #[test]
    fn shared_clear() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        s.config["providers"]["other"] =
            json!({"base_url":"https://other.org","key_env":"AMATERAS_CUSTOM_EXAMPLE"});
        assert!(update(&s, json!({"api_key":""})).unwrap().key.is_none())
    }
    #[test]
    fn alias_url() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        s.config["providers"]["example"]["api"] = "https://other.example".into();
        assert_eq!(update(&s, json!({})).err(), Some(400))
    }
    #[test]
    fn manual_name() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        s.config["providers"]["example"]["key_env"] = "MANUAL".into();
        let e = update(&s, json!({"api_key":"new"})).unwrap();
        assert!(e.key.unwrap().0.starts_with("AMATERAS_PROVIDER_"))
    }
    #[test]
    fn pooled() {
        let mut s = state(
            json!({"providers":{"example":{"base_url":"https://example.org","key_env":"AMATERAS_CUSTOM_EXAMPLE","extra_headers":{"X":"old"}}}}),
        );
        s.keys
            .insert("AMATERAS_CUSTOM_EXAMPLE".into(), "sample-value".into());
        s.config["providers"]["example"] = json!({"url":"https://old.example"});
        s.pooled.insert("example".into());
        assert_eq!(update(&s, json!({})).err(), Some(400))
    }
}

mod models {
    use super::*;
    #[test]
    fn preserve() {
        let s = state(
            json!({"providers":{"example":{"url":"https://example.org","transport":"openai","context_length":200,"models":{"small":{"tag":"preserved","context_length":200},"old":{}}}}}),
        );
        let e = update(&s, json!({})).unwrap();
        let v = &e.config["providers"]["example"];
        assert_eq!(v["models"]["small"]["tag"], "preserved");
        assert_eq!(v["context_length"], 200);
        assert_eq!(v["transport"], "openai")
    }
    #[test]
    fn clear() {
        let s = state(
            json!({"providers":{"example":{"url":"https://example.org","transport":"openai","context_length":200,"models":{"small":{"tag":"preserved","context_length":200},"old":{}}}}}),
        );
        let e = update(&s, json!({"context_length":null,"api_mode":""})).unwrap();
        let v = &e.config["providers"]["example"];
        assert!(v.get("context_length").is_none());
        assert!(v["models"]["small"].get("context_length").is_none());
        assert!(v.get("transport").is_none())
    }
    #[test]
    fn set() {
        let s = state(
            json!({"providers":{"example":{"url":"https://example.org","transport":"openai","context_length":200,"models":{"small":{"tag":"preserved","context_length":200},"old":{}}}}}),
        );
        let e = update(
            &s,
            json!({"context_length":400,"api_mode":"codex_responses"}),
        )
        .unwrap();
        let v = &e.config["providers"]["example"];
        assert_eq!(v["context_length"], 400);
        assert_eq!(v["models"]["small"]["context_length"], 400);
        assert_eq!(v["api_mode"], "codex_responses")
    }
    #[test]
    fn merge() {
        let s = state(
            json!({"providers":{"example":{"url":"https://example.org","transport":"openai","context_length":200,"models":{"small":{"tag":"preserved","context_length":200},"old":{}}}}}),
        );
        let e = update(&s, json!({"models":["large","small",""]})).unwrap();
        assert_eq!(
            endpoint_models(&e.config["providers"]["example"]),
            ["small", "large", "old"]
        )
    }
    #[test]
    fn alias() {
        let s = state(
            json!({"providers":{"example":{"url":"https://example.org","transport":"openai","context_length":200,"models":{"small":{"tag":"preserved","context_length":200},"old":{}}}}}),
        );
        let e=update(&s,json!({"model_details":[{"id":"small","canonical_model":"base","reasoning_effort":"high"}]})).unwrap();
        assert_eq!(e.config["providers"]["example"]["model"], "base");
        assert_eq!(e.config["agent"]["reasoning_overrides"]["base"], "high")
    }
    #[test]
    fn default_model() {
        let s = state(
            json!({"providers":{"example":{"url":"https://example.org","transport":"openai","context_length":200,"models":{"small":{"tag":"preserved","context_length":200},"old":{}}}}}),
        );
        let e = update(&s, json!({"make_default":true})).unwrap();
        assert_eq!(e.config["model"]["provider"], "example");
        assert_eq!(e.config["model"]["default"], "small")
    }
    #[test]
    fn addresses() {
        let s = state(
            json!({"providers":{"example":{"url":"https://example.org","transport":"openai","context_length":200,"models":{"small":{"tag":"preserved","context_length":200},"old":{}}}}}),
        );
        let e = update(&s, json!({})).unwrap();
        let v = &e.config["providers"]["example"];
        assert!(v.get("url").is_none());
        assert_eq!(v["base_url"], "https://example.org/v1")
    }
    #[test]
    fn loopback() {
        let s = state(
            json!({"providers":{"example":{"url":"https://example.org","transport":"openai","context_length":200,"models":{"small":{"tag":"preserved","context_length":200},"old":{}}}}}),
        );
        assert!(update(&s, json!({"base_url":"http://localhost:8000/v1/"})).is_ok())
    }
}
