#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::hermes_cli::web_routers::{_common::ProfileSettings, config_env::*};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use support::{get, put, request, Unavailable};
const PATH: &str = "providers/custom-endpoints";
struct Store {
    state: RefCell<EndpointState>,
    status: Cell<u16>,
    writes: Cell<usize>,
}
impl Store {
    fn new(config: Value) -> Self {
        Self {
            state: RefCell::new(EndpointState {
                config,
                ..Default::default()
            }),
            status: Cell::new(0),
            writes: Cell::new(0),
        }
    }
    fn host(&self) -> CustomEndpoints<'_> {
        CustomEndpoints {
            profiles: [("home".into(), self as &dyn EndpointStore)].into(),
            default_profile: "home",
            writable: true,
        }
    }
    fn cfg(&self) -> Value {
        self.state.borrow().config.clone()
    }
}
impl EndpointStore for Store {
    fn read(&self) -> Result<EndpointState, u16> {
        if self.status.get() == 503 {
            Err(503)
        } else {
            Ok(self.state.borrow().clone())
        }
    }
    fn managed(&self) -> bool {
        self.status.get() == 409
    }
    fn commit(&self, old: &EndpointState, change: &EndpointEdit) -> Result<(), u16> {
        if self.status.get() != 0 {
            return Err(self.status.get());
        }
        let mut state = self.state.borrow_mut();
        assert_eq!(state.config, old.config);
        if let Some((name, value)) = &change.key {
            if let Some(v) = value {
                state.keys.insert(name.clone(), v.clone());
            } else {
                state.keys.remove(name);
            }
        }
        state.config = change.config.clone();
        self.writes.set(self.writes.get() + 1);
        Ok(())
    }
}
fn save(h: &CustomEndpoints<'_>, extra: Value) -> Result<Value, u16> {
    let mut v = json!({"name":"Demo","base_url":"https://example.org/v1","model":"small"});
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    request(h, "POST", PATH, None, v)
}
fn activate(h: &CustomEndpoints<'_>, id: &str) -> Result<Value, u16> {
    request(
        h,
        "POST",
        &format!("{PATH}/{id}/activate"),
        None,
        Value::Null,
    )
}
fn delete(h: &CustomEndpoints<'_>, id: &str) -> Result<Value, u16> {
    request(h, "DELETE", &format!("{PATH}/{id}"), None, Value::Null)
}

mod read {
    use super::*;
    #[test]
    fn empty() {
        let s = Store::new(json!({}));
        let h = s.host();
        assert_eq!(get(&h, PATH).unwrap()["endpoints"], json!([]));
        assert_eq!(s.writes.get(), 0)
    }
    #[test]
    fn name() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"name":" Custom Service "})).unwrap();
        assert_eq!(
            get(&h, PATH).unwrap()["endpoints"][0]["id"],
            "custom-service"
        )
    }
    #[test]
    fn defaults() {
        let s = Store::new(json!({}));
        let h = s.host();
        let v = save(&h, json!({})).unwrap();
        assert_eq!(v["endpoints"][0]["discover_models"], true);
        assert_eq!(v["current"]["provider"], "")
    }
    #[test]
    fn hidden() {
        let s = Store::new(json!({}));
        let h = s.host();
        let v = save(&h, json!({"api_key":"abcdefghijklmn"})).unwrap();
        assert!(!v.to_string().contains("abcdefghijklmn"));
        assert_eq!(
            v["endpoints"][0]["api_key_preview"],
            "«redacted:abcd...klmn»"
        );
        assert_eq!(v["endpoints"][0]["has_api_key"], true)
    }
    #[test]
    fn short() {
        let s = Store::new(json!({}));
        let h = s.host();
        let v = save(&h, json!({"api_key":"short"})).unwrap();
        assert_eq!(v["endpoints"][0]["api_key_preview"], "«redacted:***»")
    }
    #[test]
    fn no_key() {
        let s = Store::new(json!({}));
        let h = s.host();
        let v = save(&h, json!({})).unwrap();
        assert_eq!(v["endpoints"][0]["has_api_key"], false);
        assert!(v["endpoints"][0]["api_key_preview"].is_null())
    }
    #[test]
    fn models() {
        let s = Store::new(json!({}));
        let h = s.host();
        let v = save(&h, json!({"models":["small","other","other"]})).unwrap();
        assert_eq!(v["endpoints"][0]["models"], json!(["small", "other"]))
    }
    #[test]
    fn mode() {
        let s = Store::new(json!({}));
        let h = s.host();
        for mode in [
            "codex_responses",
            "chat_completions",
            "anthropic_messages",
            "",
        ] {
            assert_eq!(
                save(&h, json!({"api_mode":mode})).unwrap()["endpoints"][0]["api_mode"],
                mode
            )
        }
    }
    #[test]
    fn context() {
        let s = Store::new(json!({}));
        let h = s.host();
        let v = save(&h, json!({"context_length":3245})).unwrap();
        assert_eq!(v["endpoints"][0]["context_length"], 3245)
    }
    #[test]
    fn provider() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"make_default":true})).unwrap();
        assert_eq!(
            get(&h, PATH).unwrap()["current"],
            json!({"provider":"demo","model":"small","base_url":"https://example.org/v1"})
        )
    }
    #[test]
    fn rollback() {
        let s = Store::new(json!({}));
        let h = s.host();
        s.status.set(500);
        assert_eq!(save(&h, json!({"api_key":"x"})), Err(500));
        assert!(s.state.borrow().keys.is_empty());
        assert_eq!(s.cfg(), json!({}))
    }
    #[test]
    fn managed() {
        let s = Store::new(json!({}));
        let h = s.host();
        s.status.set(409);
        assert_eq!(save(&h, json!({})), Err(409));
        assert!(get(&h, PATH).is_ok())
    }
    #[test]
    fn offline() {
        let s = Store::new(json!({}));
        let h = s.host();
        s.status.set(503);
        assert_eq!(get(&h, PATH), Err(503));
        assert_eq!(save(&h, json!({})), Err(503))
    }
    #[test]
    fn denied() {
        let s = Store::new(json!({}));
        let h = s.host();
        let mut h = h;
        h.writable = false;
        assert_eq!(save(&h, json!({})), Err(403));
        assert!(get(&h, PATH).is_ok())
    }
    #[test]
    fn bad_body() {
        let s = Store::new(json!({}));
        let h = s.host();
        assert_eq!(request(&h, "POST", PATH, None, json!({})), Err(422))
    }
    #[test]
    fn invalid_mode() {
        let s = Store::new(json!({}));
        let h = s.host();
        assert_eq!(save(&h, json!({"api_mode":"unknown"})), Err(422))
    }
    #[test]
    fn invalid_model() {
        let s = Store::new(json!({}));
        let h = s.host();
        assert_eq!(save(&h, json!({"model_details":[{}]})), Err(422))
    }
    #[test]
    fn profile() {
        let s = Store::new(json!({}));
        let h = s.host();
        assert_eq!(get(&h, &format!("{PATH}?profile=missing")), Err(404))
    }
    #[test]
    fn cross() {
        let s = Store::new(json!({}));
        let h = s.host();
        assert_eq!(
            request(
                &h,
                "GET",
                &format!("{PATH}?profile=other"),
                Some("home"),
                Value::Null
            ),
            Err(403)
        )
    }
    #[test]
    fn wrong_method() {
        let s = Store::new(json!({}));
        let h = s.host();
        assert!(put(&h, PATH, json!({})).is_err());
        assert_eq!(Unavailable(503).load(), Err(503))
    }
}

mod lifecycle {
    use super::*;
    #[test]
    fn activation() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        assert_eq!(
            activate(&h, "demo").unwrap(),
            json!({"ok":true,"provider":"demo","model":"small"})
        );
        assert_eq!(s.cfg()["model"]["context_length"], 8000)
    }
    #[test]
    fn reference() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        activate(&h, "demo").unwrap();
        let cfg = s.cfg();
        assert_eq!(cfg["model"]["key_env"], cfg["providers"]["demo"]["key_env"]);
        assert!(!cfg.to_string().contains("sample"))
    }
    #[test]
    fn preserve() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        save(&h, json!({"model":"other"})).unwrap();
        assert_eq!(s.state.borrow().keys.len(), 1);
        assert_eq!(s.cfg()["providers"]["demo"]["model"], "other")
    }
    #[test]
    fn clear() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        activate(&h, "demo").unwrap();
        save(&h, json!({"api_key":""})).unwrap();
        assert!(s.state.borrow().keys.is_empty());
        assert!(s.cfg()["model"].get("key_env").is_none())
    }
    #[test]
    fn move_refused() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        let before = s.cfg();
        assert_eq!(
            save(&h, json!({"base_url":"https://other.example"})),
            Err(400)
        );
        assert_eq!(s.cfg(), before);
        assert_eq!(s.writes.get(), 1)
    }
    #[test]
    fn move_address() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        activate(&h, "demo").unwrap();
        save(
            &h,
            json!({"base_url":"https://other.example","api_key":"changed"}),
        )
        .unwrap();
        assert_eq!(s.cfg()["model"]["base_url"], "https://other.example");
        assert_eq!(
            s.state.borrow().keys.values().next().cloned(),
            Some("changed".into())
        );
    }
    #[test]
    fn deletion() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        let v = delete(&h, "demo").unwrap();
        assert_eq!(v["endpoints"], json!([]));
        assert!(s.state.borrow().keys.is_empty());
    }
    #[test]
    fn detach() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        activate(&h, "demo").unwrap();
        delete(&h, "demo").unwrap();
        let m = &s.cfg()["model"];
        assert!(m.get("provider").is_none());
        assert!(m.get("base_url").is_none());
        assert!(m.get("key_env").is_none());
        assert_eq!(m["default"], "small")
    }
    #[test]
    fn inactive() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        save(&h, json!({"name":"Other","make_default":true})).unwrap();
        delete(&h, "demo").unwrap();
        assert_eq!(s.cfg()["model"]["provider"], "other")
    }
    #[test]
    fn unknown() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        assert_eq!(delete(&h, "missing"), Err(404));
        assert_eq!(activate(&h, "missing"), Err(404))
    }
    #[test]
    fn managed() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        s.status.set(409);
        assert_eq!(activate(&h, "demo"), Err(409));
        assert_eq!(delete(&h, "demo"), Err(409))
    }
    #[test]
    fn readonly() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        let mut h = h;
        h.writable = false;
        assert_eq!(activate(&h, "demo"), Err(403));
        assert_eq!(delete(&h, "demo"), Err(403))
    }
    #[test]
    fn clear_pin() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        activate(&h, "demo").unwrap();
        save(&h, json!({"context_length":0})).unwrap();
        assert!(s.cfg()["model"].get("context_length").is_none())
    }
    #[test]
    fn pin() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        activate(&h, "demo").unwrap();
        save(&h, json!({"context_length":42})).unwrap();
        assert_eq!(s.cfg()["model"]["context_length"], 42)
    }
    #[test]
    fn secret_mask() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        let v = get(&h, PATH).unwrap();
        assert_eq!(
            save(&h, json!({"api_key":v["endpoints"][0]["api_key_preview"]})),
            Err(400)
        )
    }
    #[test]
    fn profiles() {
        let s = Store::new(json!({}));
        let h = s.host();
        save(&h, json!({"api_key":"sample","context_length":8000})).unwrap();
        let q = Store::new(json!({}));
        let mut h = h;
        h.profiles.insert("q".into(), &q);
        assert_eq!(
            get(&h, &format!("{PATH}?profile=q")).unwrap()["endpoints"],
            json!([])
        );
        assert_eq!(q.writes.get(), 0)
    }
}

mod legacy {
    use super::*;
    #[test]
    fn direct() {
        let s = Store::new(
            json!({"model":{"provider":"custom","default":"old","base_url":"https://old.example"}}),
        );
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(v[0]["source"], "direct-config");
        assert_eq!(v[0]["model"], "old")
    }
    #[test]
    fn list() {
        let s = Store::new(
            json!({"custom_providers":[{"name":"Old","base_url":"https://example.org","model":"m"}]}),
        );
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(v[0]["source"], "custom_providers");
        activate(&h, "old").unwrap();
        assert_eq!(s.cfg()["providers"]["old"]["model"], "m")
    }
    #[test]
    fn remove() {
        let s = Store::new(
            json!({"custom_providers":[{"name":"Old","base_url":"https://example.org"}]}),
        );
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(v[0]["id"], "old");
        delete(&h, "old").unwrap();
        assert_eq!(s.cfg()["custom_providers"], json!([]))
    }
    #[test]
    fn mixed() {
        let s =
            Store::new(json!({"providers":{"Foo.v1":{"api":"https://example.org","model":"m"}}}));
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(v[0]["id"], "Foo.v1");
        activate(&h, "Foo.v1").unwrap();
        assert_eq!(s.cfg()["model"]["provider"], "Foo.v1")
    }
    #[test]
    fn case() {
        let s = Store::new(
            json!({"model":{"provider":"custom:example"},"providers":{"demo":{"name":"Example","base_url":"https://example.org"}}}),
        );
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(v[0]["is_current"], true);
        delete(&h, "demo").unwrap();
        assert!(s.cfg()["model"].get("provider").is_none())
    }
    #[test]
    fn dupe() {
        let s = Store::new(
            json!({"providers":{"old":{"base_url":"https://x.example"}},"custom_providers":[{"name":"Old","base_url":"https://y.example"}]}),
        );
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["source"], "providers")
    }
    #[test]
    fn redact() {
        let s = Store::new(
            json!({"providers":{"demo":{"base_url":"https://x.example?password=secret","api_key":"secret"}}}),
        );
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert!(!v.to_string().contains("secret"))
    }
    #[test]
    fn transport() {
        let s = Store::new(
            json!({"providers":{"demo":{"base_url":"https://x.example","transport":"messages"}}}),
        );
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(v[0]["api_mode"], "anthropic_messages")
    }
    #[test]
    fn incomplete() {
        let s = Store::new(json!({"providers":{"demo":{"base_url":"https://x.example"}}}));
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(v[0]["model"], "");
        assert_eq!(activate(&h, "demo"), Err(400))
    }
    #[test]
    fn unrelated() {
        let s = Store::new(json!({"providers":{"demo":{"enabled":true}}}));
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(*v, json!([]));
        assert_eq!(delete(&h, "demo"), Err(409))
    }
    #[test]
    fn migrate() {
        let s = Store::new(
            json!({"providers":{"demo":{"base_url":"https://example.org","api_key":"legacy"}}}),
        );
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(v[0]["has_api_key"], true);
        save(&h, json!({})).unwrap();
        assert!(s.cfg()["providers"]["demo"].get("api_key").is_none());
        assert_eq!(s.state.borrow().keys.len(), 1);
    }
    #[test]
    fn env_reference() {
        let s = Store::new(
            json!({"providers":{"demo":{"base_url":"https://example.org","api_key":"${EXTERNAL}"}}}),
        );
        let h = s.host();
        let v = &get(&h, PATH).unwrap()["endpoints"];
        assert_eq!(v[0]["has_api_key"], false);
        save(&h, json!({})).unwrap();
        assert_eq!(s.cfg()["providers"]["demo"]["api_key"], "${EXTERNAL}")
    }
}
