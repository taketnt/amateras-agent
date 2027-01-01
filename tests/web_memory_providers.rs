#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::hermes_cli::web_routers::{_common::ProfileSettings, memory_providers::*};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use support::{get, put, request, Unavailable};
const CONFIG: &str = "memory/providers/sample/config";
const DECLARED: &str = "memory/providers/sample/config?surface=declared";
const SETUP: &str = "memory/providers/sample/setup";
fn native() -> Panel {
    Panel::native(
        "sample",
        &json!([
        {"key":"mode","choices":["local","remote"],"default":"local"},
        {"key":"port","type":"int","minimum":1,"maximum":65535,"default":80,"when":{"mode":"remote"}},
        {"key":"password","secret":true,"env_var":"SERVICE_TOKEN","when":{"mode":"remote"}},
        {"key":"active","default":false},
        {"key":"label","default":"Default"}
        ]),
        json!({"dependencies_installed":true}),
    )
}
fn declared(storage: Storage) -> Panel {
    Panel {
        name: "sample".into(),
        label: "Sample".into(),
        docs_url: "https://example.org".into(),
        storage,
        setup: Value::Null,
        fields: vec![
            json!({"key":"count","kind":"number","aliases":["legacy"],"default":"5"}),
            json!({"key":"feature","kind":"bool","default":"true"}),
            json!({"key":"key","kind":"secret","env_key":"SERVICE_TOKEN","env_fallbacks":["BACKUP"],"aliases":["token"]}),
            json!({"key":"params","kind":"json"}),
            json!({"key":"mode","kind":"select","default":"a","options":[{"value":"a"},{"value":"b"}]}),
            json!({"key":"note","kind":"text","env_fallbacks":["NOTE"]}),
        ],
    }
}
#[derive(Default)]
struct State {
    access: Cell<u16>,
    calls: RefCell<Vec<&'static str>>,
    data: RefCell<Value>,
    env: RefCell<std::collections::BTreeMap<String, String>>,
}
struct Tx<'a>(&'a State);
impl State {
    fn host(&self) -> MemoryProviders<'_> {
        MemoryProviders {
            profiles: [("home".into(), self as &dyn ProviderStore)].into(),
            default_profile: "home",
            writable: true,
            allow_setup: true,
        }
    }
    fn log(&self) -> Vec<&'static str> {
        self.calls.borrow().clone()
    }
}
impl ProviderStore for State {
    fn transaction(&self) -> Result<Box<dyn ProviderTransaction + '_>, u16> {
        if self.access.get() == 503 {
            return Err(503);
        }
        Ok(Box::new(Tx(self)))
    }
}
impl ProviderTransaction for Tx<'_> {
    fn panel(&self, name: &str, decl: bool) -> Result<Option<Panel>, u16> {
        if name != "sample" {
            return Ok(None);
        }
        if self.0.access.get() == 502 {
            return Ok(Some(native()));
        }
        Ok(Some(if decl {
            declared(if self.0.access.get() == 501 {
                Storage::Unsupported
            } else {
                Storage::Flat
            })
        } else {
            native()
        }))
    }
    fn managed(&self) -> bool {
        self.0.access.get() == 409
    }
    fn read(&self, _: &Panel) -> Result<Snapshot, u16> {
        self.0.calls.borrow_mut().push("read");
        Ok(Snapshot {
            data: self.0.data.borrow().clone(),
            env: self.0.env.borrow().clone(),
            ..Default::default()
        })
    }
    fn allow_env(&self, _: &str) -> Result<(), u16> {
        self.0.calls.borrow_mut().push("check");
        if self.0.access.get() == 403 {
            Err(409)
        } else {
            Ok(())
        }
    }
    fn save(&self, _: &Panel, c: Changes) -> Result<(), u16> {
        self.0.calls.borrow_mut().push("save");
        if self.0.access.get() == 500 {
            return Err(500);
        }
        let next = c.merge(&self.0.data.borrow())?;
        self.0.data.replace(next);
        self.0.env.borrow_mut().extend(c.env);
        Ok(())
    }
    fn ready(&self, _: &str) -> Result<bool, u16> {
        self.0.calls.borrow_mut().push("ready");
        Ok(self.0.access.get() != 400)
    }
    fn activate(&self, _: &str) -> Result<(), u16> {
        self.0.calls.borrow_mut().push("activate");
        if self.0.access.get() == 507 {
            Err(507)
        } else {
            Ok(())
        }
    }
    fn invalidate(&self) {
        self.0.calls.borrow_mut().push("invalidate")
    }
    fn manifest(&self, name: &str) -> bool {
        name == "parked"
    }
    fn setup(&self, name: &str) -> Result<Value, u16> {
        self.0.calls.borrow_mut().push("setup");
        Ok(json!({"provider":name}))
    }
}

mod panels {
    use super::*;
    #[test]
    fn presence() {
        let p = declared(Storage::Provider);
        let s = Snapshot {
            data: json!({"count":0,"feature":false}),
            ..Default::default()
        };
        let f = p.payload(&s).unwrap();
        assert_eq!(f["fields"][0]["value"], "0");
        assert_eq!(f["fields"][1]["value"], "false");
        assert_eq!(f["fields"][1]["is_set"], true)
    }
    #[test]
    fn alias() {
        let p = declared(Storage::Provider);
        let s = Snapshot {
            data: json!({"legacy":3}),
            ..Default::default()
        };
        assert_eq!(p.payload(&s).unwrap()["fields"][0]["value"], "3")
    }
    #[test]
    fn secret_alias() {
        let p = declared(Storage::Provider);
        let s = Snapshot {
            data: json!({"token":"stored"}),
            ..Default::default()
        };
        let v = p.payload(&s).unwrap();
        assert_eq!(v["fields"][2]["is_set"], true);
        assert!(!v.to_string().contains("stored"))
    }
    #[test]
    fn fallback() {
        let p = declared(Storage::Provider);
        let s = Snapshot {
            env: [
                ("BACKUP".into(), "hidden".into()),
                ("NOTE".into(), "note value".into()),
            ]
            .into(),
            ..Default::default()
        };
        let v = p.payload(&s).unwrap();
        assert_eq!(v["fields"][2]["is_set"], true);
        assert_eq!(v["fields"][5]["value"], "note value");
        assert!(!v.to_string().contains("hidden"))
    }
    #[test]
    fn placeholder() {
        let p = declared(Storage::Provider);
        let s = Snapshot {
            placeholders: json!({"note":"hint"}),
            ..Default::default()
        };
        assert_eq!(p.payload(&s).unwrap()["fields"][5]["placeholder"], "hint")
    }
    #[test]
    fn default_state() {
        let p = declared(Storage::Provider);
        let v = p.payload(&Snapshot::default()).unwrap();
        assert_eq!(v["fields"][0]["is_set"], false);
        assert_eq!(v["fields"][0]["value"], "5")
    }
    #[test]
    fn invalid_choice() {
        let p = declared(Storage::Provider);
        let s = Snapshot {
            data: json!({"mode":"wrong"}),
            ..Default::default()
        };
        assert_eq!(p.payload(&s).unwrap()["fields"][4]["value"], "a")
    }
    #[test]
    fn raw_json() {
        let p = declared(Storage::Provider);
        let s = Snapshot {
            data: json!({"params":[1,2]}),
            ..Default::default()
        };
        assert_eq!(p.payload(&s).unwrap()["fields"][3]["value"], "[1,2]")
    }
    #[test]
    fn own_clear() {
        let p = declared(Storage::Provider);
        let c = p
            .changes(&Snapshot::default(), &json!({"count":""}))
            .unwrap();
        assert_eq!(c.fields.len(), 1);
        assert!(c.fields["count"].is_null())
    }
    #[test]
    fn own_secret() {
        let p = declared(Storage::Provider);
        let c = p
            .changes(&Snapshot::default(), &json!({"key":" fake "}))
            .unwrap();
        assert_eq!(c.provider_secrets["key"], "fake");
        assert_eq!(c.env["SERVICE_TOKEN"], "fake");
        assert!(c.fields.is_empty())
    }
    #[test]
    fn bad_secret() {
        let p = declared(Storage::Provider);
        for key in ["***", "abcd...efgh", "a\nb", "a\0b"] {
            assert!(p
                .changes(&Snapshot::default(), &json!({"key":key}))
                .is_err())
        }
    }
    #[test]
    fn duplicate() {
        let p = declared(Storage::Provider);
        let mut p = p;
        p.fields.push(p.fields[0].clone());
        assert_eq!(p.payload(&Snapshot::default()), Err(400))
    }
    #[test]
    fn unsupported() {
        let p = declared(Storage::Provider);
        let mut p = p;
        p.storage = Storage::Unsupported;
        assert!(p.changes(&Snapshot::default(), &json!({})).is_err());
        assert_eq!(
            p.payload(&Snapshot::default()).unwrap()["fields"],
            json!([])
        )
    }
    #[test]
    fn bad_env() {
        let p = declared(Storage::Provider);
        let mut p = p;
        p.fields[2]["env_key"] = "bad-name".into();
        assert!(p
            .changes(&Snapshot::default(), &json!({"key":"value"}))
            .is_err())
    }
    #[test]
    fn merge_error() {
        let p = declared(Storage::Provider);
        let c = p.changes(&Snapshot::default(), &json!({})).unwrap();
        assert_eq!(c.merge(&json!([])), Err(409))
    }
}

mod read {
    use super::*;
    #[test]
    fn defaults() {
        let s = State::default();
        let h = s.host();
        let v = get(&h, CONFIG).unwrap();
        assert_eq!(v["fields"][0]["value"], "local");
        assert_eq!(v["fields"][3]["value"], false);
        assert_eq!(v["setup"]["dependencies_installed"], true)
    }
    #[test]
    fn no_internal() {
        let s = State::default();
        let h = s.host();
        let v = get(&h, CONFIG).unwrap();
        assert!(!v.to_string().contains("SERVICE_TOKEN"));
        assert!(v["fields"][0].get("default").is_none())
    }
    #[test]
    fn declared() {
        let s = State::default();
        let h = s.host();
        let v = get(&h, DECLARED).unwrap();
        assert_eq!(v["docs_url"], "https://example.org");
        assert_eq!(v["fields"][0]["is_set"], true)
    }
    #[test]
    fn unknown() {
        let s = State::default();
        let h = s.host();
        assert_eq!(
            get(&h, "memory/providers/none/config").unwrap()["fields"],
            json!([])
        )
    }
    #[test]
    fn unknown_declared() {
        let s = State::default();
        let h = s.host();
        assert_eq!(
            get(&h, "memory/providers/none/config?surface=declared").unwrap()["docs_url"],
            ""
        )
    }
    #[test]
    fn invalid() {
        let s = State::default();
        let h = s.host();
        for name in [
            "a.b",
            "-test",
            "_start",
            "日本",
            "12345678901234567890123456789012345678901234567890123456789012345",
        ] {
            assert_eq!(
                get(&h, &format!("memory/providers/{name}/config")),
                Err(404)
            )
        }
    }
    #[test]
    fn scope() {
        let s = State::default();
        let h = s.host();
        assert_eq!(
            request(&h, "GET", CONFIG, Some("missing"), Value::Null),
            Err(404)
        )
    }
    #[test]
    fn cross() {
        let s = State::default();
        let h = s.host();
        assert_eq!(
            request(&h, "GET", DECLARED, Some("home"), Value::Null).unwrap()["name"],
            "sample"
        );
        assert_eq!(
            request(
                &h,
                "GET",
                "memory/providers/sample/config?profile=other",
                Some("home"),
                Value::Null
            ),
            Err(403)
        )
    }
    #[test]
    fn mismatch() {
        let s = State::default();
        let h = s.host();
        s.access.set(502);
        assert_eq!(get(&h, DECLARED), Err(503))
    }
    #[test]
    fn unsupported() {
        let s = State::default();
        let h = s.host();
        s.access.set(501);
        assert_eq!(get(&h, DECLARED).unwrap()["fields"], json!([]));
        assert!(s.log().is_empty())
    }
    #[test]
    fn offline() {
        let s = State::default();
        let h = s.host();
        s.access.set(503);
        assert_eq!(get(&h, CONFIG), Err(503));
        assert_eq!(Unavailable(503).load(), Err(503))
    }
    #[test]
    fn managed() {
        let s = State::default();
        let h = s.host();
        s.access.set(409);
        assert!(get(&h, CONFIG).is_ok())
    }
}

mod save {
    use super::*;
    #[test]
    fn activation() {
        let s = State::default();
        let h = s.host();
        assert_eq!(
            put(&h, CONFIG, json!({})).unwrap(),
            json!({"ok":true,"active":"sample"})
        );
        assert_eq!(s.log(), ["read", "save", "invalidate", "ready", "activate"])
    }
    #[test]
    fn declared() {
        let s = State::default();
        let h = s.host();
        assert_eq!(
            put(&h, DECLARED, json!({"values":{"feature":false}})).unwrap(),
            json!({"ok":true})
        );
        assert_eq!(s.log(), ["read", "save", "invalidate", "activate"]);
        assert_eq!(s.data.take(), json!({"feature":false}))
    }
    #[test]
    fn partial() {
        let s = State::default();
        let h = s.host();
        s.data.replace(json!({"feature":true,"legacy":5}));
        put(&h, DECLARED, json!({"values":{"count":""}})).unwrap();
        assert_eq!(s.data.take(), json!({"feature":true}))
    }
    #[test]
    fn show() {
        let s = State::default();
        let h = s.host();
        put(
            &h,
            CONFIG,
            json!({"values":{"mode":"remote","port":"8080","password":" test "}}),
        )
        .unwrap();
        assert_eq!(s.data.take()["port"], 8080);
        assert_eq!(s.env.borrow()["SERVICE_TOKEN"], "test");
        assert_eq!(s.log()[1], "check")
    }
    #[test]
    fn hide() {
        let s = State::default();
        let h = s.host();
        put(
            &h,
            CONFIG,
            json!({"values":{"mode":"local","port":999999,"password":"test"}}),
        )
        .unwrap();
        assert!(s.data.take().get("port").is_none());
        assert!(s.env.take().is_empty())
    }
    #[test]
    fn hidden_preserved() {
        let s = State::default();
        let h = s.host();
        s.data.replace(json!({"port":1234,"mode":"remote"}));
        put(&h, CONFIG, json!({"values":{"mode":"local"}})).unwrap();
        assert_eq!(s.data.take()["port"], 1234)
    }
    #[test]
    fn flat() {
        let s = State::default();
        let h = s.host();
        put(
            &h,
            DECLARED,
            json!({"values":{"key":"test","params":{"k":1}}}),
        )
        .unwrap();
        assert_eq!(s.data.take(), json!({"params":{"k":1}}));
        assert_eq!(s.env.take()["SERVICE_TOKEN"], "test")
    }
    #[test]
    fn blank() {
        let s = State::default();
        let h = s.host();
        s.env
            .borrow_mut()
            .insert("SERVICE_TOKEN".into(), "original".into());
        put(&h, DECLARED, json!({"values":{"key":"  "}})).unwrap();
        assert_eq!(s.env.take()["SERVICE_TOKEN"], "original")
    }
    #[test]
    fn readback() {
        let s = State::default();
        let h = s.host();
        put(
            &h,
            CONFIG,
            json!({"values":{"mode":"remote","password":"not_returned"}}),
        )
        .unwrap();
        let v = get(&h, CONFIG).unwrap();
        assert!(!v.to_string().contains("not_returned"));
        assert_eq!(v["fields"][2]["is_set"], true)
    }
    #[test]
    fn unsupported() {
        let s = State::default();
        let h = s.host();
        s.access.set(501);
        assert_eq!(put(&h, DECLARED, json!({})), Err(400))
    }
    #[test]
    fn unknown() {
        let s = State::default();
        let h = s.host();
        assert_eq!(
            put(&h, "memory/providers/other/config", json!({})),
            Err(404)
        )
    }
    #[test]
    fn denied() {
        let s = State::default();
        let h = s.host();
        let mut h = h;
        h.writable = false;
        assert_eq!(put(&h, CONFIG, json!({})), Err(403))
    }
    #[test]
    fn locked() {
        let s = State::default();
        let h = s.host();
        s.access.set(403);
        assert_eq!(
            put(&h, DECLARED, json!({"values":{"key":"test","count":2}})),
            Err(409)
        );
        assert_eq!(s.log(), ["read", "check"])
    }
    #[test]
    fn managed() {
        let s = State::default();
        let h = s.host();
        s.access.set(409);
        assert_eq!(put(&h, CONFIG, json!({})), Err(409));
        assert!(s.log().is_empty())
    }
    #[test]
    fn failed() {
        let s = State::default();
        let h = s.host();
        s.access.set(500);
        assert_eq!(put(&h, CONFIG, json!({})), Err(500));
        assert_eq!(s.log(), ["read", "save"])
    }
    #[test]
    fn not_ready() {
        let s = State::default();
        let h = s.host();
        s.access.set(400);
        assert_eq!(
            put(&h, CONFIG, json!({"values":{"label":"Saved"}})),
            Err(400)
        );
        assert_eq!(s.data.take()["label"], "Saved");
        assert!(!s.log().contains(&"activate"))
    }
    #[test]
    fn activation_error() {
        let s = State::default();
        let h = s.host();
        s.access.set(507);
        assert_eq!(put(&h, CONFIG, json!({})), Err(507))
    }
    #[test]
    fn invalid() {
        let s = State::default();
        let h = s.host();
        for v in [
            json!({"mode":"server"}),
            json!({"mode":"remote","port":-1}),
            json!({"active":"bad"}),
        ] {
            assert_eq!(put(&h, CONFIG, json!({"values":v})), Err(400))
        }
        assert!(!s.log().contains(&"save"))
    }
    #[test]
    fn bad_body() {
        let s = State::default();
        let h = s.host();
        assert_eq!(put(&h, CONFIG, json!({"values":[]})), Err(422))
    }
}

mod setup {
    use super::*;
    #[test]
    fn manifest() {
        let s = State::default();
        let h = s.host();
        let v = request(&h, "POST", "memory/providers/parked/setup", None, json!({})).unwrap();
        assert_eq!(v["provider"], "parked");
        assert_eq!(s.log(), ["invalidate", "setup"])
    }
    #[test]
    fn unknown() {
        let s = State::default();
        let h = s.host();
        assert_eq!(
            request(&h, "POST", "memory/providers/other/setup", None, json!({})),
            Err(404)
        )
    }
    #[test]
    fn disabled() {
        let s = State::default();
        let h = s.host();
        let mut h = h;
        h.allow_setup = false;
        assert_eq!(request(&h, "POST", SETUP, None, json!({})), Err(403))
    }
    #[test]
    fn managed() {
        let s = State::default();
        let h = s.host();
        s.access.set(409);
        assert_eq!(request(&h, "POST", SETUP, None, json!({})), Err(409))
    }
    #[test]
    fn save_first() {
        let s = State::default();
        let h = s.host();
        request(&h, "POST", SETUP, None, json!({"values":{"label":"x"}})).unwrap();
        assert_eq!(s.log(), ["read", "save", "invalidate", "setup"])
    }
    #[test]
    fn empty() {
        let s = State::default();
        let h = s.host();
        request(&h, "POST", SETUP, None, json!({})).unwrap();
        assert_eq!(s.log(), ["invalidate", "setup"])
    }
    #[test]
    fn failed() {
        let s = State::default();
        let h = s.host();
        s.access.set(500);
        assert_eq!(
            request(&h, "POST", SETUP, None, json!({"values":{"label":"x"}})),
            Err(500)
        );
        assert!(!s.log().contains(&"setup"))
    }
    #[test]
    fn bad() {
        let s = State::default();
        let h = s.host();
        assert_eq!(
            request(&h, "POST", SETUP, None, json!({"values":{"mode":"bad"}})),
            Err(400)
        );
        assert!(!s.log().contains(&"setup"))
    }
}
