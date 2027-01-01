#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::hermes_cli::{
    credential_lifecycle::{Change, Credentials},
    web_routers::{_common::ProfileSettings, config_env::*},
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};
use support::{get, put, request, Unavailable};
const ENV: &str = "env";
const SHOW: &str = "env/reveal";
const KEY: &str = "DEMO_API_KEY";
const SECRET: &str = "example-private-value";
fn provider(name: &str) -> Value {
    json!({"slug":name,"label":name,"description":"catalog","signup_url":"https://example.org","tab":"keys","api_key_env_vars":[KEY,"ALIAS_KEY"],"base_url_env_var":"DEMO_BASE_URL"})
}
fn catalog() -> EnvironmentCatalog {
    let mut c = EnvironmentCatalog::default();
    c.providers.push(provider("first"));
    c.declared.insert(
        "CHANNEL_TOKEN".into(),
        json!({"category":"messaging","tools":["channel"],"password":true}),
    );
    c.channels.extend(["CHANNEL_TOKEN".into(), "HIDDEN".into()]);
    c
}
#[derive(Default)]
struct Store {
    state: RefCell<Credentials>,
    setup: Cell<bool>,
    reads: Cell<u32>,
    saves: Cell<u32>,
    locked: Cell<bool>,
    fail: Cell<u16>,
    audit: RefCell<Vec<String>>,
}
impl Store {
    fn new() -> Self {
        let s = Self::default();
        s.state
            .borrow_mut()
            .variables
            .insert(KEY.into(), SECRET.into());
        s
    }
}
impl EnvironmentStore for Store {
    fn read(&self) -> Result<Credentials, u16> {
        self.reads.set(self.reads.get() + 1);
        if self.fail.get() == 503 {
            return Err(503);
        }
        Ok(self.state.borrow().clone())
    }
    fn writable(&self, _: &str) -> bool {
        !self.locked.get()
    }
    fn commit(&self, prev: &Credentials, c: &Change, setup: bool) -> Result<(), u16> {
        if self.fail.get() != 0 {
            return Err(self.fail.get());
        }
        assert!(&*self.state.borrow() == prev);
        self.setup.set(setup);
        self.saves.set(self.saves.get() + 1);
        self.state.replace(c.next.clone());
        Ok(())
    }
    fn audit_reveal(&self, key: &str) -> Result<(), u16> {
        if self.fail.get() == 403 {
            return Err(403);
        }
        self.audit.borrow_mut().push(key.into());
        Ok(())
    }
}
fn host<'a>(
    store: &'a Store,
    catalog: &'a EnvironmentCatalog,
    window: &'a RevealWindow,
) -> Environments<'a> {
    Environments {
        default_profile: "a",
        profiles: [("a".into(), EnvironmentProfile { store, catalog })].into(),
        writable: true,
        reveals: Some(window),
    }
}
fn show(h: &Environments<'_>, key: &str) -> Result<Value, u16> {
    request(h, "POST", SHOW, None, json!({"key":key}))
}
fn delete(h: &Environments<'_>, key: &str) -> Result<Value, u16> {
    request(h, "DELETE", ENV, None, json!({"key":key}))
}
fn change(value: &str) -> Value {
    json!({"key":KEY,"value":value})
}

mod metadata {
    use super::*;
    #[test]
    fn set() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["is_set"], json!(true))
    }
    #[test]
    fn password() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["is_password"], json!(true))
    }
    #[test]
    fn provider() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["provider"], json!("first"))
    }
    #[test]
    fn label() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["provider_label"], json!("first"))
    }
    #[test]
    fn description() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["description"], json!("catalog"))
    }
    #[test]
    fn address() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["url"], json!("https://example.org"))
    }
    #[test]
    fn primary() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["provider_primary"], json!(true))
    }
    #[test]
    fn custom() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["custom"], json!(false))
    }
    #[test]
    fn group() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["category"], json!("provider"))
    }
    #[test]
    fn advanced() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["advanced"], json!(false))
    }
    #[test]
    fn profiles() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["provider_profiles"], json!([]))
    }
    #[test]
    fn preview() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows[KEY]["redacted_value"], json!("«redacted:exam...alue»"))
    }
    #[test]
    fn secret() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert!(!rows.to_string().contains(SECRET))
    }
    #[test]
    fn channel() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows["CHANNEL_TOKEN"]["channel_managed"], true)
    }
    #[test]
    fn tools() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows["CHANNEL_TOKEN"]["tools"], json!(["channel"]))
    }
    #[test]
    fn alias() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows["ALIAS_KEY"]["provider_primary"], false)
    }
    #[test]
    fn endpoint() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert_eq!(rows["DEMO_BASE_URL"]["advanced"], true);
        assert_eq!(rows["DEMO_BASE_URL"]["is_password"], false)
    }
    #[test]
    fn missing() {
        let cat = catalog();
        let s = Store::new();
        let rows = cat.list(&s.state.borrow());
        assert!(rows["ALIAS_KEY"]["redacted_value"].is_null());
        assert_eq!(rows["ALIAS_KEY"]["is_set"], false)
    }
}

mod catalog_rows {
    use super::*;
    #[test]
    fn shared() {
        let mut cat = catalog();
        cat.providers.push(provider("second"));
        let rows = cat.list(&Credentials::default());
        assert_eq!(rows[KEY]["provider_profiles"].as_array().unwrap().len(), 2);
        assert_eq!(rows[KEY]["provider"], "first")
    }
    #[test]
    fn priority() {
        let mut cat = catalog();
        let mut d = provider("second");
        d["api_key_env_vars"] = json!(["ALIAS_KEY", KEY]);
        cat.providers.push(d);
        let r = cat.list(&Credentials::default());
        assert_eq!(r[KEY]["provider_profiles"][1]["primary"], false);
        assert_eq!(r[KEY]["provider_primary"], true)
    }
    #[test]
    fn dedupe() {
        let mut cat = catalog();
        cat.providers
            .extend([provider("second"), provider("first"), provider("second")]);
        assert_eq!(
            cat.list(&Credentials::default())[KEY]["provider_profiles"]
                .as_array()
                .unwrap()
                .len(),
            2
        )
    }
    #[test]
    fn hand() {
        let mut cat = catalog();
        cat.declared.insert(
            KEY.into(),
            json!({"description":"hand","url":"url","category":"provider"}),
        );
        let v = cat.list(&Credentials::default());
        assert_eq!(v[KEY]["description"], "hand");
        assert_eq!(v[KEY]["url"], "url")
    }
    #[test]
    fn non_provider() {
        let mut cat = catalog();
        cat.declared.insert(KEY.into(), json!({"category":"tool"}));
        assert_eq!(cat.list(&Credentials::default())[KEY]["provider"], "")
    }
    #[test]
    fn ignore() {
        let mut cat = catalog();
        cat.providers[0]["tab"] = json!("other");
        assert!(cat.list(&Credentials::default()).get(KEY).is_none())
    }
    #[test]
    fn aws() {
        let mut cat = catalog();
        cat.providers[0]["auth_type"] = json!("aws_sdk");
        assert_eq!(
            cat.list(&Credentials::default())["AWS_PROFILE"]["advanced"],
            true
        )
    }
    #[test]
    fn vertex() {
        let mut cat = catalog();
        cat.providers[0]["auth_type"] = json!("vertex");
        assert_eq!(
            cat.list(&Credentials::default())["VERTEX_CREDENTIALS_PATH"]["is_password"],
            false
        )
    }
    #[test]
    fn owners() {
        let mut cat = catalog();
        cat.providers.push(provider("second"));
        assert_eq!(cat.owners("ALIAS_KEY"), ["first", "second"])
    }
    #[test]
    fn unsupported() {
        let mut cat = catalog();
        cat.providers.clear();
        assert!(cat.owners(KEY).is_empty())
    }
}

mod timing {
    use super::*;
    #[test]
    fn sixth() {
        let w = RevealWindow::default();
        let now = Instant::now();
        for _ in 0..5 {
            w.admit(now).unwrap()
        }
        assert_eq!(w.admit(now), Err(429))
    }
    #[test]
    fn inside() {
        let w = RevealWindow::default();
        let now = Instant::now();
        for _ in 0..5 {
            w.admit(now).unwrap()
        }
        assert_eq!(w.admit(now + Duration::from_millis(29999)), Err(429))
    }
    #[test]
    fn boundary() {
        let w = RevealWindow::default();
        let now = Instant::now();
        for _ in 0..5 {
            w.admit(now).unwrap()
        }
        assert_eq!(w.admit(now + Duration::from_secs(30)), Ok(()))
    }
    #[test]
    fn next() {
        let w = RevealWindow::default();
        let now = Instant::now();
        for _ in 0..5 {
            w.admit(now).unwrap()
        }
        let next = now + Duration::from_secs(31);
        for _ in 0..5 {
            w.admit(next).unwrap()
        }
        assert_eq!(w.admit(next), Err(429))
    }
}

mod api {
    use super::*;
    #[test]
    fn listing() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        let r = get(&h, ENV).unwrap();
        assert_eq!(r[KEY]["is_set"], true);
        assert!(!r.to_string().contains(SECRET))
    }
    #[test]
    fn custom() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        s.state
            .borrow_mut()
            .variables
            .insert("MY_VAR".into(), "short".into());
        let r = get(&h, ENV).unwrap();
        assert_eq!(r["MY_VAR"]["category"], "custom");
        assert_eq!(r["MY_VAR"]["is_password"], true);
        assert_eq!(r["MY_VAR"]["redacted_value"], "«redacted:***»")
    }
    #[test]
    fn channel() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        s.state
            .borrow_mut()
            .variables
            .insert("HIDDEN".into(), SECRET.into());
        assert!(get(&h, ENV).unwrap().get("HIDDEN").is_none())
    }
    #[test]
    fn save() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        let r = put(&h, ENV, change("updated")).unwrap();
        assert_eq!(r, json!({"ok":true,"key":KEY,"config_updates":[]}));
        assert_eq!(show(&h, KEY).unwrap()["value"], "updated")
    }
    #[test]
    fn setup() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        let mut b = change("updated");
        b["provider_setup"] = json!(true);
        put(&h, ENV, b).unwrap();
        assert!(s.setup.get())
    }
    #[test]
    fn remove() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        let r = delete(&h, KEY).unwrap();
        assert_eq!(r["providers"], json!(["first"]));
        assert_eq!(r["removed"], true);
        assert!(!r.to_string().contains(SECRET));
        assert_eq!(show(&h, KEY), Err(404))
    }
    #[test]
    fn missing() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(delete(&h, "UNKNOWN"), Err(404));
        assert_eq!(s.saves.get(), 0)
    }
    #[test]
    fn reveal() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(show(&h, KEY), Ok(json!({"key":KEY,"value":SECRET})));
        assert_eq!(s.audit.borrow().as_slice(), [KEY]);
    }
    #[test]
    fn no_audit() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        s.fail.set(403);
        assert_eq!(show(&h, KEY), Err(403))
    }
    #[test]
    fn closed() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        let mut h = h;
        h.reveals = None;
        assert_eq!(show(&h, KEY), Err(403));
        assert_eq!(s.reads.get(), 0)
    }
    #[test]
    fn throttle() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        for _ in 0..5 {
            show(&h, KEY).unwrap();
        }
        assert_eq!(show(&h, KEY), Err(429));
        assert_eq!(s.reads.get(), 5)
    }
    #[test]
    fn miss_counted() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        for _ in 0..5 {
            assert_eq!(show(&h, "MISSING"), Err(404))
        }
        assert_eq!(show(&h, KEY), Err(429))
    }
    #[test]
    fn readonly() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        let mut h = h;
        h.writable = false;
        assert_eq!(put(&h, ENV, change("next")), Err(403));
        assert_eq!(delete(&h, KEY), Err(403))
    }
    #[test]
    fn locked() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        s.locked.set(true);
        assert_eq!(put(&h, ENV, change("next")), Err(409));
        assert_eq!(delete(&h, KEY), Err(409));
        assert_eq!(s.reads.get(), 0)
    }
    #[test]
    fn conflict() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        s.fail.set(409);
        assert_eq!(put(&h, ENV, change("next")), Err(409));
        assert_eq!(s.state.borrow().variables[KEY], SECRET);
    }
    #[test]
    fn failure() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        s.fail.set(500);
        assert_eq!(delete(&h, KEY), Err(500));
        assert_eq!(s.state.borrow().variables[KEY], SECRET);
    }
    #[test]
    fn read() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        s.fail.set(503);
        assert_eq!(get(&h, ENV), Err(503));
        assert_eq!(s.saves.get(), 0)
    }
    #[test]
    fn default_catalog() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert!(!EnvironmentCatalog::builtin(vec![], Default::default())
            .unwrap()
            .declared
            .is_empty());
        assert_eq!(Unavailable(503).load(), Err(503));
        assert!(get(&h, ENV).is_ok())
    }
    #[test]
    fn unknown() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(get(&h, "env?profile=missing"), Err(404))
    }
    #[test]
    fn wrong() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(
            request(
                &h,
                "PUT",
                ENV,
                Some("a"),
                json!({"key":KEY,"value":"next","profile":"b"})
            ),
            Err(403)
        )
    }
    #[test]
    fn query() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(
            request(&h, "GET", "env?profile=b", Some("a"), Value::Null),
            Err(403)
        )
    }
    #[test]
    fn other() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        let second = Store::default();
        let mut h = h;
        h.profiles.insert(
            "b".into(),
            EnvironmentProfile {
                store: &second,
                catalog: &cat,
            },
        );
        put(&h, "env?profile=b", change("next")).unwrap();
        assert_eq!(s.saves.get(), 0);
        assert_eq!(second.saves.get(), 1)
    }
    #[test]
    fn bad_name() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(delete(&h, " ENV "), Err(400));
        assert_eq!(s.reads.get(), 0)
    }
    #[test]
    fn profile_all() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(get(&h, "env?profile=all"), Err(403))
    }
    #[test]
    fn missing_value() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(put(&h, ENV, json!({"key":"KEY"})), Err(422));
        assert_eq!(s.saves.get(), 0)
    }
    #[test]
    fn missing_name() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(put(&h, ENV, json!({"value":"new"})), Err(422));
        assert_eq!(s.saves.get(), 0)
    }
    #[test]
    fn invalid_type() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(put(&h, ENV, json!({"key":"KEY","value":[]})), Err(422));
        assert_eq!(s.saves.get(), 0)
    }
    #[test]
    fn preview() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(put(&h, ENV, json!({"key":"KEY","value":"***"})), Err(400));
        assert_eq!(s.saves.get(), 0)
    }
    #[test]
    fn mask() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(
            put(&h, ENV, json!({"key":"KEY","value":"abcd...1234"})),
            Err(400)
        );
        assert_eq!(s.saves.get(), 0)
    }
    #[test]
    fn newline() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(
            put(&h, ENV, json!({"key":"KEY","value":"one\ntwo"})),
            Err(400)
        );
        assert_eq!(s.saves.get(), 0)
    }
    #[test]
    fn loader() {
        let s = Store::new();
        let cat = catalog();
        let window = RevealWindow::default();
        let h = host(&s, &cat, &window);
        assert_eq!(
            put(&h, ENV, json!({"key":"LD_PRELOAD","value":"new"})),
            Err(400)
        );
        assert_eq!(s.saves.get(), 0)
    }
}
