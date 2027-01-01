#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::hermes_cli::{
    web_routers::{
        _common::ProfileSettings,
        config_env::{Configuration, Configurations},
        save_gate::SaveGate,
    },
    web_server_config::ConfigPolicy,
};
use serde_json::{json, Value};
use std::cell::Cell;
use support::{get, put, request, Unavailable};
#[derive(Default)]
struct Policy {
    events: Cell<u32>,
    options: Cell<bool>,
    available: Cell<bool>,
}
impl ConfigPolicy for Policy {
    fn writable(&self, path: &[&str], _: &Value) -> bool {
        !path.contains(&"forbidden")
    }
    fn locked(&self, path: &[&str]) -> bool {
        path.contains(&"locked")
    }
    fn approvals_changed(&self) {
        self.events.set(self.events.get() + 1)
    }
    fn egress_status(&self) -> Result<String, u16> {
        self.available
            .get()
            .then(|| "offline".to_string())
            .ok_or(503)
    }
    fn options(&self, _: &str) -> Vec<String> {
        if self.options.get() {
            vec![
                "new-id".into(),
                " new-id ".into(),
                "".into(),
                "bad\nname".into(),
            ]
        } else {
            vec![]
        }
    }
}
fn host<'a>(settings: &'a dyn ProfileSettings, policy: &'a Policy) -> Configurations<'a> {
    Configurations {
        default_profile: "a",
        writable: true,
        profiles: [("a".into(), Configuration { settings, policy })].into(),
    }
}
fn update(cfg: Value) -> Value {
    json!({"config":cfg})
}
fn mode(v: Value) -> Value {
    update(json!({"approvals":{"mode":v}}))
}
const RAW: &str = "config?include_defaults=false";
const SCHEMA: &str = "config/schema";
const EGRESS: &str = "egress/status";

mod routes {
    use super::*;
    #[test]
    fn default_view() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(get(&h, "config").unwrap()["display"]["language"], "en")
    }
    #[test]
    fn raw() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(get(&h, RAW), Ok(json!({"model_context_length":0})))
    }
    #[test]
    fn defaults() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(get(&h, "config/defaults").unwrap()["model"], "")
    }
    #[test]
    fn fields() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(
            get(&h, SCHEMA).unwrap()["fields"]["model_context_length"]["type"],
            "number"
        )
    }
    #[test]
    fn order() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(get(&h, SCHEMA).unwrap()["category_order"][0], "general")
    }
    #[test]
    fn empty() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert!(get(&h, "config/issues").unwrap()["issues"].is_array())
    }
    #[test]
    fn egress() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        p.available.set(true);
        assert_eq!(get(&h, EGRESS), Ok(json!({"text":"offline"})))
    }
    #[test]
    fn egress_error() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(get(&h, EGRESS), Err(503))
    }
    #[test]
    fn bad_bool() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(get(&h, "config?include_defaults=maybe"), Err(422))
    }
    #[test]
    fn unknown() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(get(&h, "config?profile=b"), Err(404))
    }
    #[test]
    fn all() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(get(&h, "config?profile=all"), Err(403))
    }
    #[test]
    fn foreign() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(
            request(&h, "GET", "config?profile=b", Some("a"), Value::Null),
            Err(403)
        )
    }
    #[test]
    fn deny_body() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(
            request(
                &h,
                "PUT",
                "config",
                Some("a"),
                json!({"profile":"b","config":{}})
            ),
            Err(403)
        )
    }
    #[test]
    fn readonly() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        let mut h = h;
        h.writable = false;
        assert_eq!(put(&h, "config", update(json!({}))), Err(403));
        assert!(get(&h, RAW).is_ok())
    }
    #[test]
    fn env() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(get(&h, "env"), Err(403))
    }
    #[test]
    fn model() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(get(&h, "model/info"), Err(403))
    }
    #[test]
    fn terminal() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        p.options.set(true);
        let r = get(&h, SCHEMA).unwrap();
        let options = r["fields"]["terminal.backend"]["options"]
            .as_array()
            .unwrap();
        assert_eq!(options.iter().filter(|v| *v == "new-id").count(), 1);
        assert!(!options.iter().any(|v| v == "bad\nname"))
    }
    #[test]
    fn memory() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        p.options.set(true);
        let r = get(&h, SCHEMA).unwrap();
        let options = r["fields"]["memory.provider"]["options"]
            .as_array()
            .unwrap();
        assert_eq!(options.iter().filter(|v| *v == "new-id").count(), 1);
        assert!(!options.iter().any(|v| v == "bad\nname"))
    }
    #[test]
    fn tts() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        p.options.set(true);
        let r = get(&h, SCHEMA).unwrap();
        let options = r["fields"]["tts.provider"]["options"].as_array().unwrap();
        assert_eq!(options.iter().filter(|v| *v == "new-id").count(), 1);
        assert!(!options.iter().any(|v| v == "bad\nname"))
    }
    #[test]
    fn stt() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        p.options.set(true);
        let r = get(&h, SCHEMA).unwrap();
        let options = r["fields"]["stt.provider"]["options"].as_array().unwrap();
        assert_eq!(options.iter().filter(|v| *v == "new-id").count(), 1);
        assert!(!options.iter().any(|v| v == "bad\nname"))
    }
    #[test]
    fn voice() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        p.options.set(true);
        let r = get(&h, SCHEMA).unwrap();
        let options = r["fields"]["voice.provider"]["options"].as_array().unwrap();
        assert_eq!(options.iter().filter(|v| *v == "new-id").count(), 1);
        assert!(!options.iter().any(|v| v == "bad\nname"))
    }
    #[test]
    fn context() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        p.options.set(true);
        let r = get(&h, SCHEMA).unwrap();
        let options = r["fields"]["context.engine"]["options"].as_array().unwrap();
        assert_eq!(options.iter().filter(|v| *v == "new-id").count(), 1);
        assert!(!options.iter().any(|v| v == "bad\nname"))
    }
    #[test]
    fn dynamic() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        p.options.set(true);
        assert!(get(&h, SCHEMA).unwrap().to_string().contains("new-id"));
        p.options.set(false);
        assert!(!get(&h, SCHEMA).unwrap().to_string().contains("new-id"))
    }
}

mod writes {
    use super::*;
    #[test]
    fn missing() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(put(&h, "config", json!({})), Err(422));
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn wrong() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(put(&h, "config", json!({"config":1})), Err(422));
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn bad_path() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(
            put(
                &h,
                "config",
                json!({"config":{},"unset":[["display","language"]]})
            ),
            Err(422)
        );
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn locked() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(
            put(
                &h,
                "config",
                json!({"config":{},"unset":[["personalities","locked"]]})
            ),
            Err(409)
        );
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn denied() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(
            put(&h, "config", json!({"config":{"forbidden":true}})),
            Err(403)
        );
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn credentials() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(
            put(&h, "config", json!({"config":{"api_key":"private"}})),
            Err(403)
        );
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn route() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(
            put(&h, "config", json!({"config":{"model":"new"}})),
            Err(409)
        );
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn invalid() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(
            put(&h, "config", json!({"config":{"model_context_length":"x"}})),
            Err(400)
        );
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn context() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        put(&h, "config", update(json!({"model_context_length":1000}))).unwrap();
        assert_eq!(get(&h, RAW).unwrap()["model_context_length"], 1000)
    }
    #[test]
    fn preserve() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        put(
            &h,
            "config?preserve_language=true",
            update(json!({"display":{"language":"en"}})),
        )
        .unwrap();
        assert_eq!(s.load().unwrap()["display"]["language"], "en")
    }
    #[test]
    fn automatic() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        put(&h, "config", update(json!({"display":{"language":"en"}}))).unwrap();
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn reply() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        assert_eq!(
            put(&h, "config", update(json!({"display":{"language":"ja"}}))),
            Ok(json!({"ok":true}))
        )
    }
    #[test]
    fn roundtrip() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        let v = get(&h, "config").unwrap();
        put(&h, "config", update(v)).unwrap();
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn notify() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        put(&h, "config", mode(json!("smart"))).unwrap();
        assert_eq!(p.events.get(), 1)
    }
    #[test]
    fn normalized() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        put(&h, "config", mode(json!("SMART"))).unwrap();
        put(&h, "config", mode(json!(" smart "))).unwrap();
        assert_eq!(p.events.get(), 1)
    }
    #[test]
    fn off() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        put(&h, "config", mode(json!(false))).unwrap();
        assert_eq!(p.events.get(), 1)
    }
    #[test]
    fn unrelated() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        put(&h, "config", update(json!({"display":{"language":"ja"}}))).unwrap();
        assert_eq!(p.events.get(), 0)
    }
    #[test]
    fn other() {
        let p = Policy::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &p);
        let mut h = h;
        let second = SaveGate::new(json!({}));
        h.profiles.insert(
            "b".into(),
            Configuration {
                settings: &second,
                policy: &p,
            },
        );
        put(&h, "config?profile=b", mode(json!("off"))).unwrap();
        assert_eq!(p.events.get(), 0);
        assert_eq!(s.load().unwrap(), json!({}));
        assert_eq!(second.load().unwrap()["approvals"]["mode"], "off")
    }
}

mod storage {
    use super::*;
    #[test]
    fn managed() {
        let p = Policy::default();
        assert_eq!(
            put(&host(&Unavailable(409), &p), "config", mode(json!("off"))),
            Err(409)
        );
        assert_eq!(p.events.get(), 0)
    }
    #[test]
    fn read() {
        let p = Policy::default();
        assert_eq!(
            put(&host(&Unavailable(503), &p), "config", mode(json!("off"))),
            Err(503)
        );
        assert_eq!(p.events.get(), 0)
    }
    #[test]
    fn commit() {
        let p = Policy::default();
        assert_eq!(
            put(&host(&Unavailable(500), &p), "config", mode(json!("off"))),
            Err(500)
        );
        assert_eq!(p.events.get(), 0)
    }
    #[test]
    fn read_failed() {
        let p = Policy::default();
        assert_eq!(get(&host(&Unavailable(503), &p), RAW), Err(503))
    }
    #[test]
    fn fallback_schema() {
        let p = Policy::default();
        assert!(get(&host(&Unavailable(503), &p), SCHEMA).is_ok())
    }
    #[test]
    fn issues_failed() {
        let p = Policy::default();
        assert_eq!(get(&host(&Unavailable(503), &p), "config/issues"), Err(503))
    }
    #[test]
    fn malformed() {
        let p = Policy::default();
        let s = SaveGate::new(json!(true));
        assert_eq!(get(&host(&s, &p), RAW), Err(503))
    }
    #[test]
    fn diagnostic() {
        let p = Policy::default();
        let s = SaveGate::new(json!({"custom_providers":[{"name":"bad"}]}));
        let r = get(&host(&s, &p), "config/issues").unwrap();
        let i = &r["issues"][0];
        assert!(i["severity"].is_string() && i["message"].is_string() && i["hint"].is_string())
    }
    #[test]
    fn round_trip() {
        let p = Policy::default();
        let old = json!({"model":{"default":"m","provider":"p","api_key":"key"},"_version":2,"providers":{"demo":{"api_key":"secret"}}});
        let s = SaveGate::new(old.clone());
        let h = host(&s, &p);
        let mut body = get(&h, RAW).unwrap();
        body["display"] = json!({"language":"ja"});
        put(&h, "config", update(body)).unwrap();
        let saved = s.load().unwrap();
        assert_eq!(saved["providers"], old["providers"]);
        assert_eq!(saved["model"], old["model"]);
        assert_eq!(saved["_version"], 2)
    }
}

mod schema_host {
    use super::*;
    #[test]
    fn fallback() {
        let host = amateras_agent::hermes_cli::web_deps::HealthOnly;
        assert_eq!(
            get(&host, SCHEMA).unwrap()["fields"]["model_context_length"]["type"],
            "number"
        )
    }
    #[test]
    fn explicit() {
        let host = amateras_agent::hermes_cli::web_deps::HealthOnly;
        assert_eq!(get(&host, "config/schema?profile=a"), Err(403))
    }
}
