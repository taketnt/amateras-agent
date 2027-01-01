use amateras_agent::hermes_cli::{
    web_routers::{
        _common::ProfileSettings,
        models::{ModelCatalog, ModelProfile, AUXILIARY_TASKS},
        save_gate::SaveGate,
    },
    web_server_config::*,
};
use serde_json::{json, Value};
struct Catalog;
impl ModelCatalog for Catalog {
    fn manifest(&self, _: bool) -> Result<Value, u16> {
        Ok(json!({"providers":{"openrouter":{"models":[{"id":"some/default"}]}}}))
    }
    fn plugins(&self) -> Vec<Value> {
        vec![json!({"key":"extra"}), json!({"key":"vision"})]
    }
}
fn apply(cfg: Value, body: Value) -> Result<(Value, Value), u16> {
    let store = SaveGate::new(cfg);
    let reply = assign_model(
        &ModelProfile {
            settings: &store,
            catalog: &Catalog,
        },
        &body,
    )?;
    Ok((store.load()?, reply))
}
fn aux() -> Value {
    json!({"scope":"auxiliary","provider":"custom","task":"vision","model":"new"})
}
fn main_body() -> Value {
    json!({"scope":"main","provider":"custom","model":"new","base_url":"https://new.example/v1"})
}
fn old() -> Value {
    json!({"provider":"custom","base_url":"https://old.example/v1","default":"old","api_key":"old-key","api_mode":"old-mode","context_length":333,"timeout":42})
}
mod effort {
    use super::*;
    #[test]
    fn disabled() {
        assert_eq!(normalize_aux_effort(&json!("disabled")), Ok(json!("none")))
    }
    #[test]
    fn false_text() {
        assert_eq!(normalize_aux_effort(&json!("false")), Ok(json!("none")))
    }
    #[test]
    fn none() {
        assert_eq!(normalize_aux_effort(&json!(" NONE ")), Ok(json!("none")))
    }
    #[test]
    fn minimal() {
        assert_eq!(
            normalize_aux_effort(&json!("minimal")),
            Ok(json!("minimal"))
        )
    }
    #[test]
    fn low() {
        assert_eq!(normalize_aux_effort(&json!(" Low ")), Ok(json!("low")))
    }
    #[test]
    fn medium() {
        assert_eq!(normalize_aux_effort(&json!("medium")), Ok(json!("medium")))
    }
    #[test]
    fn high() {
        assert_eq!(normalize_aux_effort(&json!("HIGH")), Ok(json!("high")))
    }
    #[test]
    fn xhigh() {
        assert_eq!(normalize_aux_effort(&json!("xhigh")), Ok(json!("xhigh")))
    }
    #[test]
    fn max() {
        assert_eq!(normalize_aux_effort(&json!("max")), Ok(json!("max")))
    }
    #[test]
    fn ultra() {
        assert_eq!(normalize_aux_effort(&json!("ultra")), Ok(json!("ultra")))
    }
    #[test]
    fn persistent() {
        assert_eq!(
            normalize_aux_effort(&json!("persistent")),
            Ok(json!("persistent"))
        )
    }
    #[test]
    fn inherit() {
        assert_eq!(normalize_aux_effort(&Value::Null), Ok(Value::Null))
    }
    #[test]
    fn empty() {
        assert_eq!(normalize_aux_effort(&json!("")), Err(400))
    }
    #[test]
    fn invalid() {
        assert_eq!(normalize_aux_effort(&json!("full")), Err(400))
    }
    #[test]
    fn blank() {
        assert_eq!(normalize_aux_effort(&json!(" ")), Err(400))
    }
    #[test]
    fn boolean() {
        assert_eq!(normalize_aux_effort(&json!(false)), Err(400))
    }
    #[test]
    fn number() {
        assert_eq!(normalize_aux_effort(&json!(42)), Err(400))
    }
    #[test]
    fn object() {
        assert_eq!(normalize_aux_effort(&json!({"effort":"high"})), Err(400))
    }
    #[test]
    fn array() {
        assert_eq!(normalize_aux_effort(&json!(["max"])), Err(400))
    }
}

mod tasks {
    use super::*;
    #[test]
    fn builtins() {
        assert_eq!(assignment_tasks(&[]), AUXILIARY_TASKS)
    }
    #[test]
    fn order() {
        let plugins = [json!({"key":"two"}), json!({"key":"one"})];
        assert_eq!(
            &assignment_tasks(&plugins)[AUXILIARY_TASKS.len()..],
            ["two", "one"]
        )
    }
    #[test]
    fn duplicates() {
        let plugins = Catalog.plugins();
        assert_eq!(assignment_tasks(&plugins).len(), AUXILIARY_TASKS.len() + 1)
    }
    #[test]
    fn reserved() {
        assert_eq!(
            assignment_tasks(&[json!({"key":"__reset__"}), json!({}), json!({"key":" "})]),
            AUXILIARY_TASKS
        )
    }
    #[test]
    fn missing() {
        assert!(stale_aux_pins(
            &json!({"auxiliary":{"vision":{}}}),
            "openrouter",
            AUXILIARY_TASKS
        )
        .is_empty())
    }
    #[test]
    fn auto() {
        assert!(stale_aux_pins(
            &json!({"auxiliary":{"vision":{"provider":"Auto"}}}),
            "openrouter",
            AUXILIARY_TASKS
        )
        .is_empty())
    }
    #[test]
    fn inherit() {
        assert!(stale_aux_pins(
            &json!({"auxiliary":{"vision":{"provider":"main"}}}),
            "openrouter",
            AUXILIARY_TASKS
        )
        .is_empty())
    }
    #[test]
    fn implicit() {
        assert!(stale_aux_pins(
            &json!({"auxiliary":{"vision":{"provider":""}}}),
            "openrouter",
            AUXILIARY_TASKS
        )
        .is_empty())
    }
    #[test]
    fn same() {
        assert!(stale_aux_pins(
            &json!({"auxiliary":{"vision":{"provider":" OpenRouter "}}}),
            "openrouter",
            AUXILIARY_TASKS
        )
        .is_empty())
    }
    #[test]
    fn malformed() {
        assert!(stale_aux_pins(
            &json!({"auxiliary":{"vision":"invalid"}}),
            "openrouter",
            AUXILIARY_TASKS
        )
        .is_empty())
    }
    #[test]
    fn stale() {
        assert_eq!(
            stale_aux_pins(
                &json!({"auxiliary":{"extra":{"provider":"old","model":" x ","api_key":"hidden"}}}),
                "new",
                &["extra"]
            ),
            vec![json!({"provider":"old","task":"extra","model":"x"})]
        )
    }
    #[test]
    fn order_of_pins() {
        let cfg = json!({"auxiliary":{"a":{"provider":"first"},"b":{"provider":"second"}}});
        assert_eq!(stale_aux_pins(&cfg, "new", &["b", "a"])[0]["task"], "b")
    }
}

mod reset {
    use super::*;
    #[test]
    fn provider() {
        let body = json!({"scope":"auxiliary","task":"__reset__","provider":"","model":""});
        let (cfg,reply)=apply(json!({"auxiliary":{"vision":old(),"unknown":{"provider":"keep"},"voice_chat":{"reasoning_effort":"high"}}}),body).unwrap();
        assert_eq!(reply, json!({"ok":true,"scope":"auxiliary","reset":true}));
        let aux = &cfg["auxiliary"];
        assert_eq!(aux["vision"]["provider"], "auto")
    }
    #[test]
    fn model() {
        let body = json!({"scope":"auxiliary","task":"__reset__","provider":"","model":""});
        let (cfg,reply)=apply(json!({"auxiliary":{"vision":old(),"unknown":{"provider":"keep"},"voice_chat":{"reasoning_effort":"high"}}}),body).unwrap();
        assert_eq!(reply, json!({"ok":true,"scope":"auxiliary","reset":true}));
        let aux = &cfg["auxiliary"];
        assert_eq!(aux["vision"]["model"], "")
    }
    #[test]
    fn timeout() {
        let body = json!({"scope":"auxiliary","task":"__reset__","provider":"","model":""});
        let (cfg,reply)=apply(json!({"auxiliary":{"vision":old(),"unknown":{"provider":"keep"},"voice_chat":{"reasoning_effort":"high"}}}),body).unwrap();
        assert_eq!(reply, json!({"ok":true,"scope":"auxiliary","reset":true}));
        let aux = &cfg["auxiliary"];
        assert_eq!(aux["vision"]["timeout"], 42)
    }
    #[test]
    fn effort() {
        let body = json!({"scope":"auxiliary","task":"__reset__","provider":"","model":""});
        let (cfg,reply)=apply(json!({"auxiliary":{"vision":old(),"unknown":{"provider":"keep"},"voice_chat":{"reasoning_effort":"high"}}}),body).unwrap();
        assert_eq!(reply, json!({"ok":true,"scope":"auxiliary","reset":true}));
        let aux = &cfg["auxiliary"];
        assert!(aux["voice_chat"].get("reasoning_effort").is_none())
    }
    #[test]
    fn extra() {
        let body = json!({"scope":"auxiliary","task":"__reset__","provider":"","model":""});
        let (cfg,reply)=apply(json!({"auxiliary":{"vision":old(),"unknown":{"provider":"keep"},"voice_chat":{"reasoning_effort":"high"}}}),body).unwrap();
        assert_eq!(reply, json!({"ok":true,"scope":"auxiliary","reset":true}));
        let aux = &cfg["auxiliary"];
        assert_eq!(aux["extra"]["provider"], "auto")
    }
    #[test]
    fn unknown() {
        let body = json!({"scope":"auxiliary","task":"__reset__","provider":"","model":""});
        let (cfg,reply)=apply(json!({"auxiliary":{"vision":old(),"unknown":{"provider":"keep"},"voice_chat":{"reasoning_effort":"high"}}}),body).unwrap();
        assert_eq!(reply, json!({"ok":true,"scope":"auxiliary","reset":true}));
        let aux = &cfg["auxiliary"];
        assert_eq!(aux["unknown"]["provider"], "keep")
    }
    #[test]
    fn credentials() {
        let body = json!({"scope":"auxiliary","task":"__reset__","provider":"","model":""});
        let (cfg,reply)=apply(json!({"auxiliary":{"vision":old(),"unknown":{"provider":"keep"},"voice_chat":{"reasoning_effort":"high"}}}),body).unwrap();
        assert_eq!(reply, json!({"ok":true,"scope":"auxiliary","reset":true}));
        let aux = &cfg["auxiliary"];
        assert!(aux["vision"].get("api_key").is_none())
    }
    #[test]
    fn mode() {
        let body = json!({"scope":"auxiliary","task":"__reset__","provider":"","model":""});
        let (cfg,reply)=apply(json!({"auxiliary":{"vision":old(),"unknown":{"provider":"keep"},"voice_chat":{"reasoning_effort":"high"}}}),body).unwrap();
        assert_eq!(reply, json!({"ok":true,"scope":"auxiliary","reset":true}));
        let aux = &cfg["auxiliary"];
        assert!(aux["vision"].get("api_mode").is_none())
    }
    #[test]
    fn endpoint() {
        let body = json!({"scope":"auxiliary","task":"__reset__","provider":"","model":""});
        let (cfg,reply)=apply(json!({"auxiliary":{"vision":old(),"unknown":{"provider":"keep"},"voice_chat":{"reasoning_effort":"high"}}}),body).unwrap();
        assert_eq!(reply, json!({"ok":true,"scope":"auxiliary","reset":true}));
        let aux = &cfg["auxiliary"];
        assert!(aux["vision"].get("base_url").is_none())
    }
}

mod auxiliary {
    use super::*;
    #[test]
    fn one() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["task"] = json!(" VISION ");
        let (v, r) = apply(cfg, body).unwrap();
        assert_eq!(v["auxiliary"]["review"]["provider"], "keep");
        assert_eq!(r["tasks"], json!(["vision"]))
    }
    #[test]
    fn all() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["task"] = json!("");
        let (v, r) = apply(cfg, body).unwrap();
        assert_eq!(
            r["tasks"].as_array().unwrap().len(),
            AUXILIARY_TASKS.len() + 1
        );
        assert_eq!(v["auxiliary"]["extra"]["model"], "new")
    }
    #[test]
    fn invalid() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["task"] = json!("missing");
        assert_eq!(apply(cfg, body), Err(400))
    }
    #[test]
    fn blank() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["provider"] = json!(" ");
        assert_eq!(apply(cfg, body), Err(400))
    }
    #[test]
    fn inherit() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["reasoning_effort"] = Value::Null;
        let (v, r) = apply(cfg, body).unwrap();
        assert!(v["auxiliary"]["vision"].get("reasoning_effort").is_none());
        assert_eq!(r.get("reasoning_effort"), Some(&Value::Null))
    }
    #[test]
    fn voice() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["task"] = json!("voice_chat");
        body["reasoning_effort"] = Value::Null;
        assert_eq!(
            apply(cfg, body).unwrap().0["auxiliary"]["voice_chat"]["reasoning_effort"],
            ""
        )
    }
    #[test]
    fn preserve() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["model"] = json!("other");
        let v = apply(cfg, body).unwrap().0;
        assert_eq!(v["auxiliary"]["vision"]["api_key"], "old-key")
    }
    #[test]
    fn change() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["provider"] = json!("main");
        let v = apply(cfg, body).unwrap().0;
        assert!(v["auxiliary"]["vision"].get("api_key").is_none());
        assert!(v["auxiliary"]["vision"].get("base_url").is_none())
    }
    #[test]
    fn unset() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["model"] = json!("");
        assert!(apply(cfg, body)
            .unwrap()
            .1
            .get("reasoning_effort")
            .is_none())
    }
    #[test]
    fn invalid_effort() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["reasoning_effort"] = json!("no");
        assert_eq!(apply(cfg, body), Err(400))
    }
    #[test]
    fn level() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["reasoning_effort"] = json!(" DiSabled ");
        let (v, r) = apply(cfg, body).unwrap();
        assert_eq!(v["auxiliary"]["vision"]["reasoning_effort"], "none");
        assert_eq!(r["reasoning_effort"], "none")
    }
    #[test]
    fn port() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["base_url"] = json!("https://old.example:8888/v1");
        let v = apply(cfg, body).unwrap().0;
        assert_eq!(
            v["auxiliary"]["vision"]["base_url"],
            "https://old.example:8888/v1"
        );
        assert!(v["auxiliary"]["vision"].get("api_key").is_none())
    }
    #[test]
    fn path() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["base_url"] = json!("https://old.example/v2");
        let v = apply(cfg, body).unwrap().0;
        assert_eq!(
            v["auxiliary"]["vision"]["base_url"],
            "https://old.example/v2"
        );
        assert!(v["auxiliary"]["vision"].get("api_key").is_none())
    }
    #[test]
    fn host() {
        let mut body = aux();
        let cfg = json!({"auxiliary":{"vision":old(),"review":{"provider":"keep"}}});
        body["base_url"] = json!("https://new.example/v1");
        let v = apply(cfg, body).unwrap().0;
        assert_eq!(
            v["auxiliary"]["vision"]["base_url"],
            "https://new.example/v1"
        );
        assert!(v["auxiliary"]["vision"].get("api_key").is_none())
    }
}

mod main_slot {
    use super::*;
    #[test]
    fn empty() {
        let mut b = main_body();
        b["base_url"] = json!("");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn non_https() {
        let mut b = main_body();
        b["base_url"] = json!("http://example.org");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn template() {
        let mut b = main_body();
        b["base_url"] = json!("https://$HOST");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn query() {
        let mut b = main_body();
        b["base_url"] = json!("https://new.example/?auth=hidden");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn fragment() {
        let mut b = main_body();
        b["base_url"] = json!("https://new.example/#tag");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn userinfo() {
        let mut b = main_body();
        b["base_url"] = json!("https://me:pass@example.org");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn backslash() {
        let mut b = main_body();
        b["base_url"] = json!("https://bad.example\\a");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn port() {
        let mut b = main_body();
        b["base_url"] = json!("https://example.org:99999");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn whitespace() {
        let mut b = main_body();
        b["base_url"] = json!("https://foo bar");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn scheme() {
        let mut b = main_body();
        b["base_url"] = json!("ftp://foo");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn blocked() {
        let mut b = main_body();
        b["base_url"] = json!("https://api.nous.ai");
        assert_eq!(apply(json!({}), b), Err(400))
    }
    #[test]
    fn local() {
        let mut b = main_body();
        b["base_url"] = json!("http://localhost:8080/v1");
        let (v, r) = apply(json!({}), b).unwrap();
        assert_eq!(r["base_url"], "http://localhost:8080/v1");
        assert_eq!(v["model"]["base_url"], r["base_url"])
    }
    #[test]
    fn ipv4() {
        let mut b = main_body();
        b["base_url"] = json!("http://127.0.0.1/v1");
        let (v, r) = apply(json!({}), b).unwrap();
        assert_eq!(r["base_url"], "http://127.0.0.1/v1");
        assert_eq!(v["model"]["base_url"], r["base_url"])
    }
    #[test]
    fn tls() {
        let mut b = main_body();
        b["base_url"] = json!("https://host.example/v1");
        let (v, r) = apply(json!({}), b).unwrap();
        assert_eq!(r["base_url"], "https://host.example/v1");
        assert_eq!(v["model"]["base_url"], r["base_url"])
    }
    #[test]
    fn remove_api_key() {
        let mut slot = old();
        slot["api_key"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("api_key").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_api_alias_key() {
        let mut slot = old();
        slot["apiKey"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("apiKey").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_key_env() {
        let mut slot = old();
        slot["key_env"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("key_env").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_key_alias_env() {
        let mut slot = old();
        slot["keyEnv"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("keyEnv").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_api_key_env() {
        let mut slot = old();
        slot["api_key_env"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("api_key_env").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_api_alias_key_alias_env() {
        let mut slot = old();
        slot["apiKeyEnv"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("apiKeyEnv").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_key_cmd() {
        let mut slot = old();
        slot["key_cmd"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("key_cmd").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_key_alias_cmd() {
        let mut slot = old();
        slot["keyCmd"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("keyCmd").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_api_mode() {
        let mut slot = old();
        slot["api_mode"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("api_mode").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_api_alias_mode() {
        let mut slot = old();
        slot["apiMode"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("apiMode").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_extra_headers() {
        let mut slot = old();
        slot["extra_headers"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("extra_headers").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_extra_alias_headers() {
        let mut slot = old();
        slot["extraHeaders"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("extraHeaders").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_auth_token() {
        let mut slot = old();
        slot["auth_token"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("auth_token").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_headers() {
        let mut slot = old();
        slot["headers"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("headers").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_credential() {
        let mut slot = old();
        slot["credential"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("credential").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_transport() {
        let mut slot = old();
        slot["transport"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("transport").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_context_length() {
        let mut slot = old();
        slot["context_length"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("context_length").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn remove_base_alias_url() {
        let mut slot = old();
        slot["baseUrl"] = json!("previous");
        let (v, r) = apply(json!({"model":slot}), main_body()).unwrap();
        assert!(v["model"].get("baseUrl").is_none());
        assert!(!r.to_string().contains("previous"))
    }
    #[test]
    fn same() {
        let mut b = main_body();
        b["base_url"] = old()["base_url"].clone();
        b["model"] = json!("old");
        let (v, _) = apply(json!({"model":old()}), b).unwrap();
        assert_eq!(v["model"], old())
    }
    #[test]
    fn model_only() {
        let mut b = main_body();
        b["base_url"] = old()["base_url"].clone();
        let (v, _) = apply(json!({"model":old()}), b).unwrap();
        assert_eq!(v["model"]["api_key"], "old-key");
        assert!(v["model"].get("context_length").is_none())
    }
    #[test]
    fn stale() {
        let cfg = json!({"model":"legacy","auxiliary":{"extra":{"provider":"other"}}});
        let (v, r) = apply(cfg.clone(), main_body()).unwrap();
        assert_eq!(v["auxiliary"], cfg["auxiliary"]);
        assert_eq!(r["stale_aux"][0]["task"], "extra")
    }
    #[test]
    fn unrelated() {
        assert_eq!(
            apply(json!({"model":old()}), main_body()).unwrap().0["model"]["timeout"],
            42
        )
    }
}
