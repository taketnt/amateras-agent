#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::{
    agent::{
        delegation_provider::{DelegationProvider, Fields, RouteContext},
        delegation_registry::Registry,
    },
    hermes_cli::web_routers::{
        _common::{edit_settings, ProfileSettings},
        delegation::{Delegation, DelegationProfile},
        save_gate::SaveGate,
    },
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use support::{get, put, request, Unavailable};
struct Plugin(&'static str, bool);
impl DelegationProvider for Plugin {
    fn name(&self) -> &str {
        self.0
    }
    fn label(&self) -> &str {
        "Local test"
    }
    fn summary(&self) -> &str {
        "Example"
    }
    fn route_keys(&self) -> &[&str] {
        &["custom"]
    }
    fn is_available(&self) -> bool {
        self.1
    }
    fn route_task(&self, _: &Fields, _: &Value, _: &RouteContext<'_>) -> Result<Fields, String> {
        unreachable!()
    }
}
fn registry() -> Registry {
    let mut r = Registry::default();
    r.register(Box::new(Plugin("model_map", true))).unwrap();
    r.register(Box::new(Plugin("offline", false))).unwrap();
    r
}
fn profile<'a>(r: &'a Registry, s: &'a dyn ProfileSettings) -> DelegationProfile<'a> {
    DelegationProfile {
        registry: r,
        settings: s,
        profiles: vec!["work".into(), "default".into()],
    }
}
fn host<'a>(r: &'a Registry, s: &'a dyn ProfileSettings) -> Delegation<'a> {
    Delegation {
        profiles: BTreeMap::from([("default".into(), profile(r, s))]),
        default_profile: "default",
        writable: true,
    }
}
const READ: &str = "delegation/routing";
const SELECT: &str = "delegation/backend";
const MODEL: &str = "delegation/backends/model_map";
const PROFILES: &str = "delegation/backends/profile_routes";
fn model() -> Value {
    json!({"name":"a","description":"Short","provider":"local","model":"small","api_key":"example-value-for-test","custom":1})
}
fn setup() -> SaveGate<Value> {
    SaveGate::new(
        json!({"other":1,"delegation":{"backend":"model_map","backends":{"model_map":{"options":[model()],"default":"a"},"profile_routes":{"profiles":[{"name":"work"}]},"extra":{"x":2}}}}),
    )
}
fn read(h: &Delegation<'_>) -> Value {
    get(h, READ).unwrap()
}

mod view {
    use super::*;
    #[test]
    fn configured() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(read(&h)["configured"], "model_map")
    }
    #[test]
    fn builtin() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(read(&h)["backends"][0]["builtin"], true)
    }
    #[test]
    fn available() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(read(&h)["backends"][1]["available"], true)
    }
    #[test]
    fn unavailable() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(read(&h)["backends"][2]["available"], false)
    }
    #[test]
    fn keys() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(read(&h)["backends"][1]["route_keys"], json!(["custom"]))
    }
    #[test]
    fn description() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(read(&h)["backends"][1]["description"], "Example")
    }
    #[test]
    fn label() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(read(&h)["backends"][1]["label"], "Local test")
    }
    #[test]
    fn profiles() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(read(&h)["profiles"], json!(["work", "default"]))
    }
    #[test]
    fn model_default() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(read(&h)["model_map"]["default"], "a")
    }
    #[test]
    fn routes() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(read(&h)["profile_routes"]["profiles"][0]["name"], "work")
    }
    #[test]
    fn redacted() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert!(!read(&h).to_string().contains("example-value-for-test"))
    }
    #[test]
    fn ready() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert!(read(&h)["blocked_reason"].is_null())
    }
    #[test]
    fn profile_default() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert!(read(&h)["profile_routes"]["default"].is_null())
    }
    #[test]
    fn offline() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        s.save(|v| v["delegation"]["backend"] = "offline".into())
            .unwrap();
        assert_eq!(read(&h)["blocked_reason"], "delegation backend unavailable")
    }
    #[test]
    fn unregistered() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        s.save(|v| v["delegation"]["backend"] = "missing".into())
            .unwrap();
        assert_eq!(
            read(&h)["blocked_reason"],
            "delegation backend not registered"
        )
    }
    #[test]
    fn bad_rows() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        s.save(|v| {
            v["delegation"]["backends"]["model_map"]["options"] =
                json!([1,false,null,{"name":"only"}])
        })
        .unwrap();
        assert_eq!(read(&h)["model_map"]["options"], json!([{"name":"only"}]))
    }
}

mod write {
    use super::*;
    #[test]
    fn reset() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        put(&h, SELECT, json!({"backend":" "})).unwrap();
        assert_eq!(read(&h)["configured"], "default")
    }
    #[test]
    fn select() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(
            put(&h, SELECT, json!({"backend":" DEFAULT "})).unwrap(),
            json!({"ok":true,"backend":"default"})
        )
    }
    #[test]
    fn offline() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(put(&h, SELECT, json!({"backend":"offline"})), Err(400))
    }
    #[test]
    fn unknown() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(put(&h, SELECT, json!({"backend":"other"})), Err(400))
    }
    #[test]
    fn delete() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        put(&h, MODEL, json!({"options":[]})).unwrap();
        assert_eq!(
            s.load().unwrap()["delegation"]["backends"]["model_map"],
            json!({"options":[]})
        )
    }
    #[test]
    fn unaffected() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        put(&h, MODEL, json!({"options":[]})).unwrap();
        assert_eq!(s.load().unwrap()["delegation"]["backends"]["extra"]["x"], 2);
        assert_eq!(s.load().unwrap()["other"], 1)
    }
    #[test]
    fn profiles() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        put(
            &h,
            PROFILES,
            json!({"profiles":[{"name":"default"}],"default":"default"}),
        )
        .unwrap();
        assert_eq!(read(&h)["profile_routes"]["default"], "default")
    }
    #[test]
    fn clear_profiles() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        put(&h, PROFILES, json!({"profiles":[]})).unwrap();
        assert_eq!(read(&h)["profile_routes"]["profiles"], json!([]))
    }
    #[test]
    fn extension() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        let mut v = model();
        v["custom"] = 3.into();
        assert_eq!(
            put(&h, MODEL, json!({"options":[v]})).unwrap()["model_map"]["options"][0]["custom"],
            3
        )
    }
    #[test]
    fn response() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        let v = put(&h, MODEL, json!({"options":[model()]})).unwrap();
        assert!(!v.to_string().contains("example-value-for-test"))
    }
    #[test]
    fn roundtrip() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        let v = read(&h);
        put(&h, MODEL, v["model_map"].clone()).unwrap();
        assert_eq!(
            s.load().unwrap()["delegation"]["backends"]["model_map"]["options"][0],
            model()
        )
    }
    #[test]
    fn rollback() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        let before = s.load().unwrap();
        assert_eq!(put(&h, MODEL, json!({"options":[model(),{}]})), Err(400));
        assert_eq!(s.load().unwrap(), before)
    }
    #[test]
    fn stale() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        let old = s.load().unwrap();
        put(&h, SELECT, json!({"backend":"default"})).unwrap();
        assert_eq!(s.replace(&old, &json!({})), Err(409))
    }
    #[test]
    fn empty() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        s.save(|v| *v = json!({})).unwrap();
        put(&h, SELECT, json!({"backend":"model_map"})).unwrap();
        assert_eq!(
            s.load().unwrap(),
            json!({"delegation":{"backend":"model_map"}})
        )
    }
    #[test]
    fn malformed_0() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(put(&h, SELECT, json!({})), Err(422))
    }
    #[test]
    fn malformed_1() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(put(&h, MODEL, json!({})), Err(422))
    }
    #[test]
    fn malformed_2() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(put(&h, PROFILES, json!({})), Err(422))
    }
}

mod access {
    use super::*;
    #[test]
    fn readonly() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        let mut h = h;
        h.writable = false;
        assert_eq!(put(&h, SELECT, json!({"backend":"default"})), Err(403));
        assert!(get(&h, READ).is_ok())
    }
    #[test]
    fn foreign() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(
            request(
                &h,
                "PUT",
                PROFILES,
                Some("default"),
                json!({"profile":"other","profiles":[]})
            ),
            Err(403)
        )
    }
    #[test]
    fn unknown() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(get(&h, "delegation/routing?profile=missing"), Err(404))
    }
    #[test]
    fn reserved() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        assert_eq!(get(&h, "delegation/routing?profile=all"), Err(403))
    }
    #[test]
    fn own() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        let mut h = h;
        let other = SaveGate::new(json!({}));
        h.profiles.insert("work".into(), profile(&r, &other));
        assert_eq!(
            request(&h, "GET", READ, Some("work"), Value::Null).unwrap()["configured"],
            "default"
        )
    }
    #[test]
    fn target() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        let mut h = h;
        let other = SaveGate::new(json!({}));
        h.profiles.insert("work".into(), profile(&r, &other));
        put(&h, SELECT, json!({"profile":"work","backend":"model_map"})).unwrap();
        assert_eq!(other.load().unwrap()["delegation"]["backend"], "model_map")
    }
    #[test]
    fn corrupt() {
        let r = registry();
        let s = setup();
        let h = host(&r, &s);
        s.save(|v| *v = Value::Null).unwrap();
        assert_eq!(put(&h, SELECT, json!({"backend":"default"})), Err(503))
    }
}

mod store {
    use super::*;
    #[test]
    fn status_409() {
        let r = registry();
        assert_eq!(
            put(
                &host(&r, &Unavailable(409)),
                SELECT,
                json!({"backend":"default"})
            ),
            Err(409)
        )
    }
    #[test]
    fn status_500() {
        let r = registry();
        assert_eq!(
            put(
                &host(&r, &Unavailable(500)),
                SELECT,
                json!({"backend":"default"})
            ),
            Err(500)
        )
    }
    #[test]
    fn status_503() {
        let r = registry();
        assert_eq!(
            put(
                &host(&r, &Unavailable(503)),
                SELECT,
                json!({"backend":"default"})
            ),
            Err(503)
        )
    }
    #[test]
    fn noop() {
        assert_eq!(
            edit_settings(&Unavailable(500), |_| Ok(json!("no change"))),
            Ok(json!("no change"))
        )
    }
}
